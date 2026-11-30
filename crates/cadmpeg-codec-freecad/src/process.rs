//! Manufacturing records a `FreeCAD` CAM job stores on `Path::` and `CAM::` objects.
//!
//! The property names and enumeration lists are the CAM workbench's. A stored
//! path stays a native toolpath. This module does not decode G-code motions.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParamRef};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken};
use cadmpeg_ir::design::ids::{
    OperationId, PresetId, ProcessParameterId, ProgramId, SetupId, ToolId, ToolpathId,
};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, OrderedSelection, PickTarget, Picked, Picks, Selection,
    SetSelection,
};
use cadmpeg_ir::design::units::{AngularSpeed, Feed, Quantity, ValueKind};
use cadmpeg_ir::process::limits::{Height, HeightFrom, HeightRole};
use cadmpeg_ir::process::operation::{
    DrillingClass, GeometryRole, GeometrySource, MillingClass, ModifierKind, Operation,
    OperationClass, OperationKind, ProcessGeometry, Tooling,
};
use cadmpeg_ir::process::setup::{
    AxisClass, FunctionStep, JobKind, NcFunction, Program, ProgramOutput, ProgramStep, Setup, Step,
    WorkOffset, WorkpieceSetup,
};
use cadmpeg_ir::process::stock::{
    BoxAlignment, BoxOffsets, StockPlacement, StockRule, StockShape, Wcs, WcsOrientation, WcsOrigin,
};
use cadmpeg_ir::process::technology::{
    Coolant, CutMode, FeedRate, FeedRole, Spindle, SpindleDirection, Technology,
};
use cadmpeg_ir::process::tool::{Cutter, NcNumbers, Preset, Tool, ToolClass};
use cadmpeg_ir::process::toolpath::{Toolpath, ToolpathContent};
use cadmpeg_ir::process::{Choice, ProcessDimension, WorkpieceSelection};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{codec_id, FeatureId};

use crate::loss::FreecadLossCode;
use crate::native::{ObjectRecord, PropertyBody, PropertyRecord, ValueRecord};
use crate::placement::placement_matrix_unreported;

/// Whether the document stores a CAM object. A `Path::Feature` with no proxy
/// is a stored path, not a job or an operation. Draft `PathArray` is not one
/// either: its type does not start with `Path::` or `CAM::`.
pub(crate) fn holds_manufacturing(objects: &[ObjectRecord], properties: &[PropertyRecord]) -> bool {
    let mut props: HashMap<&str, Vec<&PropertyRecord>> = HashMap::new();
    for property in properties {
        props
            .entry(property.owner.as_str())
            .or_default()
            .push(property);
    }
    objects.iter().any(|object| {
        manufacturing_type(&object.type_name)
            && proxy_class(props.get(object.id().as_str()).map_or(&[], Vec::as_slice)).is_some()
    })
}

/// Reads jobs, tools, and operations into `ir.process`.
///
/// A design-depth caller has already projected design features, so a pick can
/// name one. Geometry depth does not call this.
pub(crate) fn project(
    ir: &mut cadmpeg_ir::document::CadIr,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if !holds_manufacturing(objects, properties) {
        return Ok(());
    }
    let mut graph = Graph::new(objects, properties);
    for feature in &ir.design.features {
        graph
            .features
            .insert(id_key(feature.id.as_str()).to_owned(), feature.id.clone());
    }
    let mut jobs = Vec::new();
    let mut controllers = Vec::new();
    let mut drafts = Vec::new();
    for object in objects {
        if !manufacturing_type(&object.type_name) {
            continue;
        }
        let Some(class) = proxy_class(graph.props(object.id())) else {
            continue;
        };
        if is_job(&class) {
            jobs.push(object.id().clone());
        } else if is_controller(&class) {
            controllers.push(object.id().clone());
        } else if is_bit(&class) || is_stock_class(&class) || class == "SetupSheet" {
            // A bit or a stock solid is reached from the link that uses it.
        } else {
            drafts.push(Draft::new(object, &class, &graph));
        }
    }
    let mut presets = HashMap::new();
    let mut tools = HashMap::new();
    for controller_id in &controllers {
        emit_controller(ir, &graph, controller_id, &mut tools, &mut presets, losses)?;
    }
    let mut reached = HashSet::new();
    for job_id in &jobs {
        emit_job(ir, &graph, job_id, &drafts, &presets, &mut reached, losses)?;
    }
    for draft in &drafts {
        if !reached.contains(&draft.object_id) {
            give(
                losses,
                format!("{} is not in a job", graph.label(&draft.object_id)),
            );
        }
    }
    Ok(())
}

struct Graph<'a> {
    objects: HashMap<String, &'a ObjectRecord>,
    props: HashMap<String, Vec<&'a PropertyRecord>>,
    features: HashMap<String, FeatureId>,
}

impl<'a> Graph<'a> {
    fn new(objects: &'a [ObjectRecord], properties: &'a [PropertyRecord]) -> Self {
        let mut by_id = HashMap::new();
        for object in objects {
            by_id.insert(object.id().clone(), object);
        }
        let mut props = HashMap::new();
        for property in properties {
            props
                .entry(property.owner.clone())
                .or_insert_with(Vec::new)
                .push(property);
        }
        Self {
            objects: by_id,
            props,
            features: HashMap::new(),
        }
    }

    fn object(&self, id: &str) -> Option<&'a ObjectRecord> {
        self.objects.get(id).copied()
    }

    fn props(&self, id: &str) -> &[&'a PropertyRecord] {
        match self.props.get(id) {
            Some(properties) => properties.as_slice(),
            None => &[],
        }
    }

    fn label(&self, id: &str) -> String {
        self.object(id).map_or_else(
            || id.to_owned(),
            |object| display_name(object, self.props(object.id())),
        )
    }
}

struct Draft {
    object_id: String,
    kind: DraftKind,
}

enum DraftKind {
    Operation,
    Modifier { base: String },
    Function,
}

impl Draft {
    fn new(object: &ObjectRecord, class: &str, graph: &Graph<'_>) -> Self {
        let props = graph.props(object.id());
        let kind = if function_class(class, props) {
            DraftKind::Function
        } else if let Some(base) = dressup_base(props) {
            DraftKind::Modifier { base }
        } else {
            DraftKind::Operation
        };
        Self {
            object_id: object.id().clone(),
            kind,
        }
    }
}

fn emit_controller(
    ir: &mut cadmpeg_ir::document::CadIr,
    graph: &Graph<'_>,
    controller_id: &str,
    tools: &mut HashMap<String, ToolId>,
    presets: &mut HashMap<String, PresetId>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(controller) = graph.object(controller_id) else {
        return Ok(());
    };
    let props = graph.props(controller_id);
    let class = proxy_class(props).unwrap_or_else(|| "ToolController".to_owned());
    let key = id_key(controller_id);
    let name = display_name(controller, props);
    let mut unstated = false;
    let tool_id = match first_link(prop(props, "Tool")) {
        Some(bit_id) if graph.object(&bit_id).is_some() => {
            if let Some(existing) = tools.get(&bit_id) {
                existing.clone()
            } else {
                let id = emit_bit(ir, graph, &bit_id, losses)?;
                tools.insert(bit_id, id.clone());
                id
            }
        }
        Some(_) => {
            give(losses, format!("{name} tool link does not name a tool bit"));
            unstated = true;
            bare_tool(ir, key, &class, controller_id)?
        }
        None => {
            give(losses, format!("{name} stores no tool bit"));
            unstated = true;
            bare_tool(ir, key, &class, controller_id)?
        }
    };
    let preset_id =
        PresetId::mint(format!("fcstd:process:preset#{key}")).map_err(CodecError::malformed)?;
    let mut skip = structural_names();
    skip.insert("Tool".to_owned());
    let mut technology = blank_technology();
    if let Some(feed) = speed(prop(props, "HorizFeed")) {
        technology
            .feeds
            .insert(FeedRole::Cutting, FeedRate::PerTime(lit(feed)));
        skip.insert("HorizFeed".to_owned());
    }
    if let Some(feed) = speed(prop(props, "VertFeed")) {
        technology
            .feeds
            .insert(FeedRole::Plunge, FeedRate::PerTime(lit(feed)));
        skip.insert("VertFeed".to_owned());
    }
    if let Some(rpm) = number(prop(props, "SpindleSpeed")) {
        match AngularSpeed::new(rpm * std::f64::consts::PI / 30.0) {
            Some(speed) => {
                technology.spindle = Some(Spindle::Rotation(lit(speed)));
                skip.insert("SpindleSpeed".to_owned());
            }
            None => {
                give(losses, format!("{name} spindle speed is not a finite RPM"));
                unstated = true;
            }
        }
    }
    if let Some(property) = prop(props, "SpindleDir") {
        match enumeration(property, Some(&["Forward", "Reverse", "None"])) {
            Some(EnumText::Text(text)) => match text.as_str() {
                "Forward" => {
                    technology.spindle_direction = Some(chosen(SpindleDirection::Clockwise));
                    skip.insert("SpindleDir".to_owned());
                }
                "Reverse" => {
                    technology.spindle_direction = Some(chosen(SpindleDirection::CounterClockwise));
                    skip.insert("SpindleDir".to_owned());
                }
                "None" => {
                    technology.spindle_direction = Some(chosen(SpindleDirection::Off));
                    skip.insert("SpindleDir".to_owned());
                }
                _ => {
                    give(
                        losses,
                        format!("{name} spindle direction {text} is not stated"),
                    );
                    unstated = true;
                }
            },
            Some(EnumText::Index(index)) => {
                give(
                    losses,
                    format!("{name} spindle direction index {index} has no list"),
                );
                unstated = true;
            }
            None => {}
        }
    }
    let mut nc = blank_nc();
    if let Some(number) = integer(prop(props, "ToolNumber")) {
        if let Ok(number) = u32::try_from(number) {
            nc.number = Some(lit(number));
            skip.insert("ToolNumber".to_owned());
        } else {
            give(losses, format!("{name} tool number is negative"));
            unstated = true;
        }
    }
    let owner = cadmpeg_ir::process::groups::ProcessOwner::Preset(preset_id.clone());
    emit_parameters(
        &mut Out { ir, losses },
        props,
        &ParameterNaming {
            skip: &skip,
            class: &class,
            object_key: key,
            prefix: "",
        },
        &owner,
        &mut unstated,
    )?;
    ir.process.presets.push(Preset {
        id: preset_id.clone(),
        tool: tool_id,
        name: Some(name),
        nc,
        technology,
        unstated: unstated.then_some(Unstated::Members),
        native_ref: Some(controller_id.to_owned()),
    });
    presets.insert(controller_id.to_owned(), preset_id);
    Ok(())
}

fn bare_tool(
    ir: &mut cadmpeg_ir::document::CadIr,
    key: &str,
    class: &str,
    native_ref: &str,
) -> Result<ToolId, CodecError> {
    let id = ToolId::mint(format!("fcstd:process:tool#{key}")).map_err(CodecError::malformed)?;
    ir.process.tools.push(Tool {
        id: id.clone(),
        name: None,
        class: ToolClass::Unclassified,
        native_kind: native_name(class)?,
        library: None,
        unit: None,
        nc: blank_nc(),
        cutter: blank_cutter(),
        insert: None,
        holder: None,
        material: None,
        chip_load: None,
        catalog: None,
        unstated: Some(Unstated::Members),
        native_ref: Some(native_ref.to_owned()),
    });
    Ok(id)
}

fn emit_bit(
    ir: &mut cadmpeg_ir::document::CadIr,
    graph: &Graph<'_>,
    bit_id: &str,
    losses: &mut Vec<LossNote>,
) -> Result<ToolId, CodecError> {
    let Some(bit) = graph.object(bit_id) else {
        return bare_tool(ir, id_key(bit_id), "ToolBit", bit_id);
    };
    let props = graph.props(bit_id);
    let class = proxy_class(props).unwrap_or_else(|| "ToolBit".to_owned());
    let key = id_key(bit_id);
    let name = display_name(bit, props);
    let id = ToolId::mint(format!("fcstd:process:tool#{key}")).map_err(CodecError::malformed)?;
    let mut unstated = false;
    let mut skip = structural_names();
    let mut cutter = blank_cutter();
    cutter.diameter = tool_length(
        prop(props, "Diameter"),
        false,
        &name,
        "Diameter",
        losses,
        &mut unstated,
    );
    cutter.flute_length = tool_length(
        prop(props, "FluteLength"),
        false,
        &name,
        "FluteLength",
        losses,
        &mut unstated,
    );
    cutter.shank_diameter = tool_length(
        prop(props, "ShankDiameter"),
        false,
        &name,
        "ShankDiameter",
        losses,
        &mut unstated,
    );
    cutter.corner_radius = tool_length(
        prop(props, "CornerRadius"),
        true,
        &name,
        "CornerRadius",
        losses,
        &mut unstated,
    );
    cutter.tip_diameter = tool_length(
        prop(props, "TipDiameter"),
        true,
        &name,
        "TipDiameter",
        losses,
        &mut unstated,
    );
    for mapped in [
        "Diameter",
        "FluteLength",
        "ShankDiameter",
        "CornerRadius",
        "TipDiameter",
    ] {
        if prop(props, mapped).is_some() && cutter_mapped(&cutter, mapped) {
            skip.insert(mapped.to_owned());
        }
    }
    if let Some(flutes) = integer(prop(props, "Flutes")) {
        match u32::try_from(flutes) {
            Ok(flutes) if flutes > 0 => {
                cutter.flutes = Some(lit(flutes));
                skip.insert("Flutes".to_owned());
            }
            _ => {
                give(losses, format!("{name} flute count is not positive"));
                unstated = true;
            }
        }
    }
    if prop(props, "Shape").is_some() || prop(props, "BitBody").is_some() {
        give(
            losses,
            format!("{name} stores a solid the tool record does not state"),
        );
        unstated = true;
        skip.insert("Shape".to_owned());
        skip.insert("BitBody".to_owned());
    }
    let shape_name = text_of(prop(props, "ShapeName"));
    let library_text = text_of(prop(props, "BitShape")).or_else(|| text_of(prop(props, "File")));
    skip.insert("ShapeName".to_owned());
    skip.insert("BitShape".to_owned());
    skip.insert("File".to_owned());
    let native = shape_name
        .clone()
        .or_else(|| library_text.as_deref().map(file_name).map(str::to_owned))
        .unwrap_or_else(|| class.clone());
    let library = library_text.as_deref().and_then(|value| {
        NonBlankString::new(value.trim()).map(cadmpeg_ir::process::tool::LibraryRef::Uri)
    });
    let owner = cadmpeg_ir::process::groups::ProcessOwner::Tool(id.clone());
    emit_parameters(
        &mut Out { ir, losses },
        props,
        &ParameterNaming {
            skip: &skip,
            class: &class,
            object_key: key,
            prefix: "",
        },
        &owner,
        &mut unstated,
    )?;
    ir.process.tools.push(Tool {
        id: id.clone(),
        name: Some(name),
        class: ToolClass::Unclassified,
        native_kind: native_name(&native)?,
        library,
        unit: None,
        nc: blank_nc(),
        cutter,
        insert: None,
        holder: None,
        material: None,
        chip_load: None,
        catalog: None,
        unstated: unstated.then_some(Unstated::Members),
        native_ref: Some(bit_id.to_owned()),
    });
    Ok(id)
}

fn emit_job(
    ir: &mut cadmpeg_ir::document::CadIr,
    graph: &Graph<'_>,
    job_id: &str,
    drafts: &[Draft],
    presets: &HashMap<String, PresetId>,
    reached: &mut HashSet<String>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(job) = graph.object(job_id) else {
        return Ok(());
    };
    let props = graph.props(job_id);
    let class = proxy_class(props).unwrap_or_else(|| "ObjectJob".to_owned());
    let key = id_key(job_id);
    let name = display_name(job, props);
    let scope = crate::product::document_definition_id()?;
    if !ir.design.scopes.iter().any(|item| item.definition == scope) {
        give(
            losses,
            format!("{name} has no design body, so it is not a setup"),
        );
        let mut ignored = false;
        for step in operation_steps(
            graph,
            prop(props, "Operations"),
            drafts,
            reached,
            losses,
            &mut ignored,
        ) {
            let object_id = match &step {
                StepRef::Operation(object_id) | StepRef::Function(object_id) => object_id,
            };
            reach_chain(object_id, drafts, reached);
        }
        return Ok(());
    }
    let setup_id =
        SetupId::mint(format!("fcstd:process:setup#{key}")).map_err(CodecError::malformed)?;
    let program_id =
        ProgramId::mint(format!("fcstd:process:program#{key}")).map_err(CodecError::malformed)?;
    let mut setup_unstated = false;
    let mut program_unstated = false;
    let (job_kind, axes) = match job_kind(prop(props, "JobType")) {
        JobRead::Absent => (None, None),
        JobRead::Stated(kind, axes) => (kind, axes),
        JobRead::Index(index) => {
            give(
                losses,
                format!("{name} job type index {index} is outside 2D, 2.5D, Lathe, and Multiaxis"),
            );
            setup_unstated = true;
            push_parameter(
                ir,
                key,
                "JobType",
                cadmpeg_ir::process::groups::ProcessOwner::Setup(setup_id.clone()),
                Some(ValueKind::Integer),
                text_definition(),
                Some(ParameterValue::Integer(index)),
            )?;
            (None, None)
        }
    };
    let mut work_offsets = Vec::new();
    if let Some(fixtures) = prop(props, "Fixtures") {
        let stored = string_list(fixtures);
        let mut other = false;
        for fixture in &stored {
            if fixture == "G54" {
                if let Some(number) = std::num::NonZeroU32::new(1) {
                    work_offsets.push(chosen(WorkOffset::Number(number)));
                }
            } else if !fixture.is_empty() {
                other = true;
                give(losses, format!("{name} work offset {fixture} is not G54"));
            }
        }
        if other {
            setup_unstated = true;
            push_parameter(
                ir,
                key,
                "Fixtures",
                cadmpeg_ir::process::groups::ProcessOwner::Setup(setup_id.clone()),
                Some(ValueKind::Text),
                text_definition(),
                Some(ParameterValue::Text(stored.join("\n"))),
            )?;
        }
    }
    let mut post = None;
    if let Some(property) = prop(props, "PostProcessor") {
        match enumeration(property, None) {
            Some(EnumText::Text(text)) if !text.is_empty() => {
                post = NonBlankString::new(text);
            }
            Some(EnumText::Index(index)) => {
                give(
                    losses,
                    format!("{name} post processor index {index} is not a name"),
                );
                program_unstated = true;
                push_parameter(
                    ir,
                    key,
                    "PostProcessor",
                    cadmpeg_ir::process::groups::ProcessOwner::Program(program_id.clone()),
                    Some(ValueKind::Integer),
                    text_definition(),
                    Some(ParameterValue::Integer(index)),
                )?;
            }
            _ => {}
        }
    }
    let mut output = blank_output();
    let mut output_consumed = false;
    if let Some(path) = text_of(prop(props, "PostProcessorOutputFile")) {
        if path.contains('%') {
            push_parameter(
                ir,
                key,
                "PostProcessorOutputFile",
                cadmpeg_ir::process::groups::ProcessOwner::Program(program_id.clone()),
                Some(ValueKind::Text),
                text_definition(),
                Some(ParameterValue::Text(path)),
            )?;
            output_consumed = true;
        } else if !path.is_empty() {
            output = split_output(&path);
            output_consumed = true;
        } else {
            output_consumed = true;
        }
    }
    let placement = transform_of(prop(props, "Placement"));
    if prop(props, "Placement").is_some() && placement.is_none() {
        give(losses, format!("{name} placement is not a frame"));
        setup_unstated = true;
    }
    let wcs_placement = placement.filter(|transform| transform != &Transform::identity());
    let stock = stock_of(
        &mut Out { ir, losses },
        graph,
        prop(props, "Stock"),
        key,
        &setup_id,
        &name,
        &mut setup_unstated,
    )?;
    let workpieces = workpieces_of(
        graph,
        prop(props, "Model"),
        &name,
        losses,
        &mut setup_unstated,
    );
    let workpiece_keys: Vec<HashSet<String>> = workpieces
        .iter()
        .map(|placed| placed.keys.clone())
        .collect();
    let placed = workpieces.into_iter().map(|placed| placed.setup).collect();
    if let Some(sheet_id) = first_link(prop(props, "SetupSheet")) {
        if let Some(sheet) = graph.object(&sheet_id) {
            let sheet_props = graph.props(sheet.id());
            let sheet_class = proxy_class(sheet_props).unwrap_or_default();
            emit_parameters(
                &mut Out { ir, losses },
                sheet_props,
                &ParameterNaming {
                    skip: &structural_names(),
                    class: &sheet_class,
                    object_key: id_key(sheet.id()),
                    prefix: "SetupSheet.",
                },
                &cadmpeg_ir::process::groups::ProcessOwner::Setup(setup_id.clone()),
                &mut setup_unstated,
            )?;
        } else {
            give(
                losses,
                format!("{name} setup sheet link does not name an object"),
            );
            setup_unstated = true;
        }
    }
    let steps = operation_steps(
        graph,
        prop(props, "Operations"),
        drafts,
        reached,
        losses,
        &mut setup_unstated,
    );
    let mut operations = Vec::new();
    let mut emitted = HashMap::new();
    for step in &steps {
        if let StepRef::Operation(object_id) = step {
            emit_operation_tree(
                &mut Out { ir, losses },
                graph,
                object_id,
                drafts,
                presets,
                &workpiece_keys,
                &mut OperationWalk {
                    reached,
                    emitted: &mut emitted,
                    operations: &mut operations,
                },
            )?;
        }
    }
    let mut step_list = Vec::new();
    for step in &steps {
        match step {
            StepRef::Operation(object_id) => {
                if let Some(id) = emitted.get(object_id) {
                    step_list.push(Step::Operation(id.clone()));
                }
            }
            StepRef::Function(object_id) => {
                reached.insert(object_id.clone());
                let Some(draft) = drafts.iter().find(|draft| &draft.object_id == object_id) else {
                    continue;
                };
                if let Some(function) = function_step(graph, draft, losses)? {
                    step_list.push(Step::Function(function));
                }
                emit_function_parameters(
                    ir,
                    graph,
                    object_id,
                    &setup_id,
                    losses,
                    &mut setup_unstated,
                )?;
            }
        }
    }
    ir.process.operations.extend(operations);
    let mut program_skip = structural_names();
    for name in [
        "JobType",
        "Fixtures",
        "Stock",
        "Operations",
        "Model",
        "SetupSheet",
        "Tools",
        "PostProcessor",
        "PostProcessorOutputFile",
    ] {
        program_skip.insert(name.to_owned());
    }
    if !output_consumed {
        program_skip.remove("PostProcessorOutputFile");
    }
    let program_names = [
        "SplitOutput",
        "PostProcessorArgs",
        "GeometryTolerance",
        "CycleTime",
        "Description",
        "OrderOutputBy",
        "LastPostProcessDate",
        "LastPostProcessOutput",
        "PostProcessorOutputFile",
    ];
    let mut program_props = Vec::new();
    let mut setup_props = Vec::new();
    for property in props {
        if program_names.contains(&property.name.as_str()) && !program_skip.contains(&property.name)
        {
            program_props.push(*property);
        } else if !program_skip.contains(&property.name)
            && !program_names.contains(&property.name.as_str())
        {
            setup_props.push(*property);
        }
    }
    emit_parameters(
        &mut Out { ir, losses },
        &program_props,
        &ParameterNaming {
            skip: &HashSet::new(),
            class: &class,
            object_key: key,
            prefix: "",
        },
        &cadmpeg_ir::process::groups::ProcessOwner::Program(program_id.clone()),
        &mut program_unstated,
    )?;
    emit_parameters(
        &mut Out { ir, losses },
        &setup_props,
        &ParameterNaming {
            skip: &HashSet::new(),
            class: &class,
            object_key: key,
            prefix: "",
        },
        &cadmpeg_ir::process::groups::ProcessOwner::Setup(setup_id.clone()),
        &mut setup_unstated,
    )?;
    ir.process.setups.push(Setup {
        id: setup_id.clone(),
        scope,
        name: Some(name.clone()),
        job: job_kind.map(chosen),
        axes,
        steps: step_list,
        workpieces: placed,
        fixtures: None,
        stock: stock.map(chosen),
        wcs: Wcs {
            orientation: Some(chosen(WcsOrientation::Model)),
            origin: Some(chosen(WcsOrigin::ModelOrigin)),
            placement: wcs_placement,
        },
        work_offsets,
        machine: None,
        unstated: setup_unstated.then_some(Unstated::Members),
        native_ref: Some(job_id.to_owned()),
    });
    ir.process.programs.push(Program {
        id: program_id,
        name: Some(name),
        steps: vec![ProgramStep::Setup(setup_id)],
        post,
        machine: None,
        output,
        unstated: program_unstated.then_some(Unstated::Members),
        native_ref: Some(job_id.to_owned()),
    });
    Ok(())
}

enum StepRef {
    Operation(String),
    Function(String),
}

fn operation_steps(
    graph: &Graph<'_>,
    operations: Option<&PropertyRecord>,
    drafts: &[Draft],
    reached: &mut HashSet<String>,
    losses: &mut Vec<LossNote>,
    setup_unstated: &mut bool,
) -> Vec<StepRef> {
    let Some(operations) = operations else {
        return Vec::new();
    };
    let Some(group_id) = first_link(Some(operations)) else {
        return Vec::new();
    };
    let Some(group) = graph.object(&group_id) else {
        give(
            losses,
            format!("operations link {group_id} does not name an object"),
        );
        *setup_unstated = true;
        return Vec::new();
    };
    let mut listed = Vec::new();
    for child in links_of(prop(graph.props(group.id()), "Group")) {
        if let Some(object) = graph.object(&child) {
            if object.type_name == "App::DocumentObjectGroup"
                || object.type_name == "Path::FeatureCompoundPython"
            {
                give(
                    losses,
                    format!("{} is a group in the operation list", graph.label(&child)),
                );
                *setup_unstated = true;
                continue;
            }
        }
        if let Some(draft) = drafts.iter().find(|draft| draft.object_id == child) {
            listed.push(draft);
        } else {
            give(
                losses,
                format!(
                    "{} is in the operation list and is not an operation",
                    graph.label(&child)
                ),
            );
            *setup_unstated = true;
        }
    }
    let edges: HashMap<String, String> = listed
        .iter()
        .filter_map(|draft| match &draft.kind {
            DraftKind::Modifier { base } => Some((draft.object_id.clone(), base.clone())),
            _ => None,
        })
        .collect();
    let cyclic = cyclic_ids(&edges);
    for object_id in &cyclic {
        give(
            losses,
            format!("{} is in a dressup cycle", graph.label(object_id)),
        );
        reached.insert(object_id.clone());
        *setup_unstated = true;
    }
    let mut kept: Vec<&Draft> = listed
        .into_iter()
        .filter(|draft| !cyclic.contains(&draft.object_id))
        .collect();
    kept.retain(|draft| match &draft.kind {
        DraftKind::Modifier { base } => {
            let base_ok = drafts.iter().any(|candidate| {
                candidate.object_id == *base && !matches!(candidate.kind, DraftKind::Function)
            }) && !cyclic.contains(base);
            if !base_ok {
                give(
                    losses,
                    format!(
                        "{} dressup base is not an operation",
                        graph.label(&draft.object_id)
                    ),
                );
                reached.insert(draft.object_id.clone());
                *setup_unstated = true;
            }
            base_ok
        }
        _ => true,
    });
    let wrapped: HashSet<String> = kept
        .iter()
        .filter_map(|draft| match &draft.kind {
            DraftKind::Modifier { base } => Some(base.clone()),
            _ => None,
        })
        .collect();
    let mut refs = Vec::new();
    for draft in kept {
        if wrapped.contains(&draft.object_id) {
            give(
                losses,
                format!(
                    "{} is listed with the dressup that wraps it",
                    graph.label(&draft.object_id)
                ),
            );
            *setup_unstated = true;
            continue;
        }
        refs.push(match draft.kind {
            DraftKind::Function => StepRef::Function(draft.object_id.clone()),
            _ => StepRef::Operation(draft.object_id.clone()),
        });
    }
    refs
}

struct Out<'a> {
    ir: &'a mut cadmpeg_ir::document::CadIr,
    losses: &'a mut Vec<LossNote>,
}

struct OperationWalk<'a> {
    reached: &'a mut HashSet<String>,
    emitted: &'a mut HashMap<String, OperationId>,
    operations: &'a mut Vec<Operation>,
}

#[derive(Clone, Copy)]
struct ParameterNaming<'a> {
    skip: &'a HashSet<String>,
    class: &'a str,
    object_key: &'a str,
    prefix: &'a str,
}

fn emit_operation_tree(
    out: &mut Out<'_>,
    graph: &Graph<'_>,
    object_id: &str,
    drafts: &[Draft],
    presets: &HashMap<String, PresetId>,
    workpiece_keys: &[HashSet<String>],
    walk: &mut OperationWalk<'_>,
) -> Result<(), CodecError> {
    let Out { ir, losses } = out;
    let OperationWalk {
        reached,
        emitted,
        operations,
    } = walk;
    if emitted.contains_key(object_id) {
        return Ok(());
    }
    let Some(index) = drafts.iter().position(|draft| draft.object_id == object_id) else {
        reached.insert(object_id.to_owned());
        return Ok(());
    };
    if matches!(drafts[index].kind, DraftKind::Function) {
        reached.insert(object_id.to_owned());
        return Ok(());
    }
    if let DraftKind::Modifier { base } = &drafts[index].kind {
        let base = base.clone();
        emit_operation_tree(
            &mut Out { ir, losses },
            graph,
            &base,
            drafts,
            presets,
            workpiece_keys,
            &mut OperationWalk {
                reached,
                emitted,
                operations,
            },
        )?;
    }
    if emitted.contains_key(object_id) {
        reached.insert(object_id.to_owned());
        return Ok(());
    }
    let mut operation = build_operation(
        ir,
        graph,
        &drafts[index],
        presets,
        workpiece_keys,
        emitted,
        losses,
    )?;
    if matches!(drafts[index].kind, DraftKind::Modifier { .. })
        && operation.tooling.is_none()
        && prop(graph.props(object_id), "ToolController").is_none()
    {
        let inherited = match &operation.kind {
            OperationKind::Modifier { inputs, .. } => inputs.first().and_then(|input| {
                operations
                    .iter()
                    .find(|item| &item.id == input)
                    .and_then(|item| item.tooling.clone())
            }),
            OperationKind::Machining { .. } => None,
        };
        operation.tooling = inherited;
    }
    emitted.insert(object_id.to_owned(), operation.id.clone());
    reached.insert(object_id.to_owned());
    operations.push(operation);
    Ok(())
}

fn build_operation(
    ir: &mut cadmpeg_ir::document::CadIr,
    graph: &Graph<'_>,
    draft: &Draft,
    presets: &HashMap<String, PresetId>,
    workpiece_keys: &[HashSet<String>],
    emitted: &HashMap<String, OperationId>,
    losses: &mut Vec<LossNote>,
) -> Result<Operation, CodecError> {
    let object = graph
        .object(&draft.object_id)
        .ok_or_else(|| CodecError::malformed("operation object missing"))?;
    let props = graph.props(object.id());
    let class = proxy_class(props).unwrap_or_else(|| object.type_name.clone());
    let key = id_key(object.id());
    let name = display_name(object, props);
    let id = OperationId::mint(format!("fcstd:process:operation#{key}"))
        .map_err(CodecError::malformed)?;
    let mut unstated = false;
    let mut skip = structural_names();
    let expressions = expression_map(prop(props, "ExpressionEngine"));
    let mut class_kind = machining_class(&class).unwrap_or(OperationClass::Unclassified);
    if matches!(class_kind, OperationClass::Drilling(_)) && drilling_widens(props) {
        class_kind = OperationClass::Unclassified;
        unstated = true;
        give(
            losses,
            format!("{name} stores a cycle the drilling class does not state"),
        );
    }
    let kind = match &draft.kind {
        DraftKind::Modifier { base } => {
            skip.insert("Base".to_owned());
            let inputs = emitted.get(base).cloned().into_iter().collect();
            OperationKind::Modifier {
                modifier: modifier_kind(&class).unwrap_or(ModifierKind::Unclassified),
                inputs,
            }
        }
        _ => OperationKind::Machining {
            class: class_kind,
            phase: None,
        },
    };
    let tooling = match first_link(prop(props, "ToolController")) {
        Some(controller) => {
            skip.insert("ToolController".to_owned());
            match presets.get(&controller) {
                Some(preset) => Some(Tooling::Preset(preset.clone())),
                None => {
                    give(
                        losses,
                        format!("{name} tool controller is not a controller"),
                    );
                    unstated = true;
                    None
                }
            }
        }
        None => None,
    };
    let mut technology = blank_technology();
    let owner = cadmpeg_ir::process::groups::ProcessOwner::Operation(id.clone());
    if let Some(step) = length_dimension(
        ir,
        prop(props, "StepDown"),
        expressions.get("StepDown").map(String::as_str),
        key,
        &owner,
        "StepDown",
    )? {
        technology.stepdown = Some(step);
        skip.insert("StepDown".to_owned());
    }
    if let Some(mode) = cut_mode(
        prop(props, "CutMode"),
        &class,
        &mut Out { ir, losses },
        key,
        &owner,
        &name,
        &mut unstated,
    )? {
        technology.cut_mode = Some(mode);
        skip.insert("CutMode".to_owned());
    }
    if let Some(coolant) = coolant(prop(props, "CoolantMode")) {
        technology.coolant = Some(coolant);
        skip.insert("CoolantMode".to_owned());
    }
    let mut heights = BTreeMap::new();
    for (property_name, role) in [
        ("ClearanceHeight", HeightRole::Clearance),
        ("SafeHeight", HeightRole::Retract),
        ("RetractHeight", HeightRole::Feed),
        ("StartDepth", HeightRole::Top),
        ("FinalDepth", HeightRole::Bottom),
    ] {
        if let Some(offset) = length_dimension(
            ir,
            prop(props, property_name),
            expressions.get(property_name).map(String::as_str),
            key,
            &owner,
            property_name,
        )? {
            heights.insert(
                role,
                Height {
                    from: Some(chosen(HeightFrom::Wcs)),
                    offset: Some(offset),
                },
            );
            skip.insert(property_name.to_owned());
        }
    }
    let geometry = geometry_of(props, &graph.features, workpiece_keys, &mut skip);
    for computed in [
        "OpStartDepth",
        "OpFinalDepth",
        "OpToolDiameter",
        "OpStockZMax",
        "OpStockZMin",
    ] {
        if prop(props, computed).is_some() {
            let definition = if let Some(expression) = expressions.get(computed) {
                expression_definition(expression)
            } else {
                cadmpeg_ir::process::groups::ProcessDefinition::Computed
            };
            let value = number(prop(props, computed))
                .and_then(|number| FiniteReal::new(number).map(ParameterValue::Number));
            push_parameter(
                ir,
                key,
                computed,
                owner.clone(),
                Some(ValueKind::Quantity(Quantity::LENGTH)),
                definition,
                value,
            )?;
            skip.insert(computed.to_owned());
        }
    }
    if text_of(prop(props, "Comment")).is_some_and(|text| !text.is_empty()) {
        skip.insert("Comment".to_owned());
    }
    if prop(props, "Active").is_some() {
        skip.insert("Active".to_owned());
    }
    if prop(props, "Positions").is_some() {
        give(losses, format!("{name} tab positions are not read"));
        unstated = true;
        skip.insert("Positions".to_owned());
    }
    emit_parameters(
        &mut Out { ir, losses },
        props,
        &ParameterNaming {
            skip: &skip,
            class: &class,
            object_key: key,
            prefix: "",
        },
        &owner,
        &mut unstated,
    )?;
    if prop(props, "Path").is_some_and(|property| !unreadable(property)) {
        let toolpath_id = ToolpathId::mint(format!("fcstd:process:toolpath#{key}"))
            .map_err(CodecError::malformed)?;
        ir.process.toolpaths.push(Toolpath {
            id: toolpath_id,
            operation: id.clone(),
            feature: None,
            configuration: None,
            status: EvaluationStatus::Current,
            content: ToolpathContent::Native(required_text("Path::PropertyPath")?),
        });
    }
    Ok(Operation {
        id,
        name: Some(name),
        comment: text_of(prop(props, "Comment")).filter(|text| !text.is_empty()),
        kind,
        native_kind: native_name(&class)?,
        tooling,
        features: Vec::new(),
        groups: Vec::new(),
        geometry,
        heights,
        radii: BTreeMap::new(),
        axial: BTreeMap::new(),
        technology,
        tool_frame: None,
        tool_axis: None,
        leads: None,
        plunge: None,
        linking: None,
        cycle: None,
        suppressed: bool_of(prop(props, "Active")).map(|active| lit(!active)),
        configuration_states: BTreeMap::new(),
        optional: None,
        unstated: unstated.then_some(Unstated::Members),
        native_ref: Some(object.id().clone()),
    })
}

fn function_step(
    graph: &Graph<'_>,
    draft: &Draft,
    losses: &mut Vec<LossNote>,
) -> Result<Option<FunctionStep>, CodecError> {
    let Some(object) = graph.object(&draft.object_id) else {
        return Ok(None);
    };
    let props = graph.props(object.id());
    let class = proxy_class(props).unwrap_or_else(|| object.type_name.clone());
    let name = display_name(object, props);
    if prop(props, "Path").is_some() {
        give(
            losses,
            format!("{name} stores Path::PropertyPath on a function step"),
        );
    }
    let function = match class.as_str() {
        "Stop" | "ObjectStop" => NcFunction::Stop,
        "OptionalStop" | "ObjectOptionalStop" => NcFunction::OptionalStop,
        "Comment" | "ObjectComment" => {
            NcFunction::Message(text_of(prop(props, "Comment")).unwrap_or_default())
        }
        "Fixture" | "ObjectFixture" => {
            fixture_function(prop(props, "Fixture"), &class, &name, losses)?
        }
        _ => {
            let Some(gcode) = prop(props, "Gcode") else {
                give(losses, format!("{name} stores no G-code"));
                return Ok(None);
            };
            NcFunction::Code(string_list(gcode).join("\n"))
        }
    };
    Ok(Some(FunctionStep {
        function,
        suppressed: bool_of(prop(props, "Active")).map(|active| !active),
        native_ref: Some(object.id().clone()),
    }))
}

fn emit_function_parameters(
    ir: &mut cadmpeg_ir::document::CadIr,
    graph: &Graph<'_>,
    object_id: &str,
    setup_id: &SetupId,
    losses: &mut Vec<LossNote>,
    unstated: &mut bool,
) -> Result<(), CodecError> {
    let Some(object) = graph.object(object_id) else {
        return Ok(());
    };
    let props = graph.props(object.id());
    let class = proxy_class(props).unwrap_or_default();
    let expressions = expression_map(prop(props, "ExpressionEngine"));
    let mut skip = structural_names();
    for name in ["Gcode", "Active", "Comment", "Fixture"] {
        if !expressions.contains_key(name) {
            skip.insert(name.to_owned());
        }
    }
    emit_parameters(
        &mut Out { ir, losses },
        props,
        &ParameterNaming {
            skip: &skip,
            class: &class,
            object_key: id_key(object.id()),
            prefix: &format!("{}.", id_key(object.id())),
        },
        &cadmpeg_ir::process::groups::ProcessOwner::Setup(setup_id.clone()),
        unstated,
    )
}

fn reach_chain(object_id: &str, drafts: &[Draft], reached: &mut HashSet<String>) {
    if !reached.insert(object_id.to_owned()) {
        return;
    }
    let Some(base) = drafts.iter().find_map(|draft| match &draft.kind {
        DraftKind::Modifier { base } if draft.object_id == object_id => Some(base.clone()),
        _ => None,
    }) else {
        return;
    };
    reach_chain(&base, drafts, reached);
}

fn fixture_function(
    property: Option<&PropertyRecord>,
    class: &str,
    name: &str,
    losses: &mut Vec<LossNote>,
) -> Result<NcFunction, CodecError> {
    let Some(text) = property
        .and_then(|property| text_of(Some(property)))
        .filter(|text| !text.is_empty())
    else {
        return Ok(NcFunction::Native(
            required_text(class).or_else(|_| required_text("Fixture"))?,
        ));
    };
    if text == "G54" {
        if let Some(number) = std::num::NonZeroU32::new(1) {
            return Ok(NcFunction::WorkOffset(WorkOffset::Number(number)));
        }
    }
    give(losses, format!("{name} fixture {text} is not G54"));
    Ok(NcFunction::Native(
        required_text(&text).or_else(|_| required_text(class))?,
    ))
}

struct PlacedWorkpiece {
    setup: WorkpieceSetup,
    keys: HashSet<String>,
}

fn workpieces_of(
    graph: &Graph<'_>,
    model: Option<&PropertyRecord>,
    job_name: &str,
    losses: &mut Vec<LossNote>,
    unstated: &mut bool,
) -> Vec<PlacedWorkpiece> {
    let Some(model_id) = first_link(model) else {
        return Vec::new();
    };
    let Some(model) = graph.object(&model_id) else {
        give(
            losses,
            format!("{job_name} model link does not name an object"),
        );
        *unstated = true;
        return Vec::new();
    };
    let mut placed = Vec::new();
    for child in links_of(prop(graph.props(model.id()), "Group")) {
        let Some(clone) = graph.object(&child) else {
            continue;
        };
        let props = graph.props(clone.id());
        if text_of(prop(props, "PathResource")).as_deref() != Some("Model") {
            continue;
        }
        let link_properties: Vec<_> = props
            .iter()
            .copied()
            .filter(|property| {
                property.type_name.contains("PropertyLink")
                    && !property.type_name.contains("LinkSub")
            })
            .collect();
        if link_properties.len() != 1 {
            give(
                losses,
                format!(
                    "{} model clone does not store one source link",
                    graph.label(&child)
                ),
            );
            *unstated = true;
            continue;
        }
        let targets = links_of(Some(link_properties[0]));
        if targets.is_empty() {
            give(
                losses,
                format!("{} model clone link is empty", graph.label(&child)),
            );
            *unstated = true;
            continue;
        }
        let mut picks = Vec::new();
        let mut keys = HashSet::new();
        for target in targets {
            keys.insert(id_key(&target).to_owned());
            picks.extend(picks_for(graph, &target, &[]));
        }
        let Some(selection) = set_selection(picks) else {
            give(
                losses,
                format!("{} model clone picks repeat", graph.label(&child)),
            );
            *unstated = true;
            continue;
        };
        let placement = transform_of(prop(props, "Placement"))
            .filter(|transform| transform != &Transform::identity());
        placed.push(PlacedWorkpiece {
            setup: WorkpieceSetup {
                workpiece: selection,
                placement,
            },
            keys,
        });
    }
    placed
}

fn stock_of(
    out: &mut Out<'_>,
    graph: &Graph<'_>,
    stock: Option<&PropertyRecord>,
    job_key: &str,
    setup_id: &SetupId,
    job_name: &str,
    unstated: &mut bool,
) -> Result<Option<StockRule>, CodecError> {
    let Out { ir, losses } = out;
    let Some(stock_id) = first_link(stock) else {
        return Ok(None);
    };
    let Some(stock) = graph.object(&stock_id) else {
        give(
            losses,
            format!("{job_name} stock link does not name an object"),
        );
        *unstated = true;
        return Ok(None);
    };
    let props = graph.props(stock.id());
    let class = proxy_class(props).unwrap_or_default();
    let mode = stock_mode(props, &class);
    let placement_present = prop(props, "Placement").is_some();
    let placement = transform_of(prop(props, "Placement"));
    let label = graph.label(stock.id());
    let owner = cadmpeg_ir::process::groups::ProcessOwner::Setup(setup_id.clone());
    let rule = match mode {
        StockMode::FromBase => {
            if placement_present && placement.is_none() {
                *unstated = true;
                give(losses, format!("{label} placement is not a frame"));
            }
            let low = [
                stock_length(prop(props, "ExtXneg")),
                stock_length(prop(props, "ExtYneg")),
                stock_length(prop(props, "ExtZneg")),
            ];
            let high = [
                stock_length(prop(props, "ExtXpos")),
                stock_length(prop(props, "ExtYpos")),
                stock_length(prop(props, "ExtZpos")),
            ];
            Some(StockRule::Relative(BoxOffsets { low, high }))
        }
        StockMode::Box => {
            let size = [
                stock_length(prop(props, "Length")),
                stock_length(prop(props, "Width")),
                stock_length(prop(props, "Height")),
            ];
            if size.iter().any(Option::is_none) {
                *unstated = true;
                give(
                    losses,
                    format!("{} box stock is missing a side", graph.label(stock.id())),
                );
            }
            Some(StockRule::Fixed {
                shape: StockShape::Box { size },
                placement: fixed_placement(placement, placement_present, &label, losses, unstated),
            })
        }
        StockMode::Cylinder => {
            *unstated = true;
            if prop(props, "Radius").is_some() {
                give(
                    losses,
                    format!("{label} stores a radius the cylinder does not state"),
                );
                if let Some(radius) = number(prop(props, "Radius")) {
                    if let Some(length) = Length::new(radius) {
                        push_parameter(
                            ir,
                            job_key,
                            "Radius",
                            owner.clone(),
                            Some(ValueKind::Quantity(Quantity::LENGTH)),
                            text_definition(),
                            FiniteReal::new(length.get()).map(ParameterValue::Number),
                        )?;
                    }
                }
            } else {
                give(losses, format!("{label} cylinder stores no diameter"));
            }
            let length = stock_length(prop(props, "Height"));
            if length.is_none() {
                give(
                    losses,
                    format!("{label} cylinder stock is missing its height"),
                );
            }
            Some(StockRule::Fixed {
                shape: StockShape::Cylinder {
                    diameter: None,
                    length,
                },
                placement: fixed_placement(placement, placement_present, &label, losses, unstated),
            })
        }
        StockMode::Other => {
            if placement_present && placement.is_none() {
                give(losses, format!("{label} placement is not a frame"));
            }
            *unstated = true;
            give(losses, format!("{label} stock rule is not stated"));
            None
        }
    };
    let mut skip = structural_names();
    for name in [
        "StockType",
        "Base",
        "Length",
        "Width",
        "Height",
        "Radius",
        "ExtXneg",
        "ExtXpos",
        "ExtYneg",
        "ExtYpos",
        "ExtZneg",
        "ExtZpos",
    ] {
        skip.insert(name.to_owned());
    }
    let mut stock_unstated = false;
    emit_parameters(
        &mut Out { ir, losses },
        props,
        &ParameterNaming {
            skip: &skip,
            class: &class,
            object_key: id_key(stock.id()),
            prefix: "Stock.",
        },
        &owner,
        &mut stock_unstated,
    )?;
    if stock_unstated {
        *unstated = true;
    }
    Ok(rule)
}

fn fixed_placement(
    placement: Option<Transform>,
    present: bool,
    label: &str,
    losses: &mut Vec<LossNote>,
    unstated: &mut bool,
) -> StockPlacement {
    if let Some(transform) = placement {
        return StockPlacement::Transform(transform);
    }
    *unstated = true;
    if present {
        give(losses, format!("{label} placement is not a frame"));
    } else {
        give(losses, format!("{label} stock placement is absent"));
    }
    unaligned()
}

enum StockMode {
    FromBase,
    Box,
    Cylinder,
    Other,
}

fn stock_mode(props: &[&PropertyRecord], class: &str) -> StockMode {
    if let Some(text) = text_of(prop(props, "StockType")) {
        return match text.as_str() {
            "FromBase" => StockMode::FromBase,
            "CreateBox" => StockMode::Box,
            "CreateCylinder" => StockMode::Cylinder,
            _ => StockMode::Other,
        };
    }
    match class {
        "StockFromBase" => StockMode::FromBase,
        "StockCreateBox" => StockMode::Box,
        "StockCreateCylinder" => StockMode::Cylinder,
        _ => StockMode::Other,
    }
}

fn geometry_of(
    props: &[&PropertyRecord],
    features: &HashMap<String, FeatureId>,
    workpiece_keys: &[HashSet<String>],
    skip: &mut HashSet<String>,
) -> Vec<ProcessGeometry> {
    let mut geometry = Vec::new();
    if let Some(base) = prop(props, "Base") {
        if base.type_name.contains("LinkSub") {
            skip.insert("Base".to_owned());
            if let Some(source) = selection_source(base, features, workpiece_keys) {
                geometry.push(ProcessGeometry {
                    role: GeometryRole::Machine,
                    source,
                    slot: None,
                    combine: None,
                });
            }
        }
    }
    if let Some(disabled) = prop(props, "Disabled") {
        if disabled.type_name.contains("Link") && !disabled.type_name.contains("Bool") {
            skip.insert("Disabled".to_owned());
            if let Some(source) = selection_source(disabled, features, workpiece_keys) {
                geometry.push(ProcessGeometry {
                    role: GeometryRole::Exclude,
                    source,
                    slot: None,
                    combine: None,
                });
            }
        }
    }
    geometry
}

fn selection_source(
    property: &PropertyRecord,
    features: &HashMap<String, FeatureId>,
    workpiece_keys: &[HashSet<String>],
) -> Option<GeometrySource> {
    let mut grouped: BTreeMap<Option<u32>, Vec<Picked>> = BTreeMap::new();
    for (object, subs) in link_subs(property) {
        let key = id_key(&object).to_owned();
        let slot = workpiece_keys
            .iter()
            .position(|keys| keys.contains(&key))
            .and_then(|index| u32::try_from(index).ok());
        let feature = features.get(&key).cloned();
        let picks = if subs.is_empty() {
            vec![object_pick(&object, feature)]
        } else {
            subs.into_iter()
                .filter_map(|sub| {
                    let native = NonBlankString::new(sub)?;
                    Some(Picked {
                        target: PickTarget::Native {
                            within: feature.clone().map(NativeOwner::Feature),
                        },
                        context: None,
                        native: Some(NativeName {
                            codec: codec_id!("fcstd"),
                            value: NativeNameValue::Text(native),
                        }),
                        domain: None,
                        witness: None,
                        resolved: None,
                    })
                })
                .collect()
        };
        grouped.entry(slot).or_default().extend(picks);
    }
    let mut selections = Vec::new();
    for (workpiece, picks) in grouped {
        let selection = ordered_selection(picks)?;
        selections.push(WorkpieceSelection {
            workpiece,
            selection,
        });
    }
    (!selections.is_empty()).then_some(GeometrySource::Selection(selections))
}

fn picks_for(graph: &Graph<'_>, object_id: &str, subs: &[String]) -> Vec<Picked> {
    let key = id_key(object_id).to_owned();
    let feature = graph.features.get(&key).cloned();
    if subs.is_empty() {
        vec![object_pick(object_id, feature)]
    } else {
        subs.iter()
            .filter_map(|sub| {
                let native = NonBlankString::new(sub.clone())?;
                Some(Picked {
                    target: PickTarget::Native {
                        within: feature.clone().map(NativeOwner::Feature),
                    },
                    context: None,
                    native: Some(NativeName {
                        codec: codec_id!("fcstd"),
                        value: NativeNameValue::Text(native),
                    }),
                    domain: None,
                    witness: None,
                    resolved: None,
                })
            })
            .collect()
    }
}

fn object_pick(object_id: &str, feature: Option<FeatureId>) -> Picked {
    let target = match feature {
        Some(feature) => PickTarget::FeatureResult(feature),
        None => PickTarget::Native { within: None },
    };
    let native = (matches!(target, PickTarget::Native { .. }))
        .then(|| {
            NonBlankString::new(id_key(object_id)).map(|text| NativeName {
                codec: codec_id!("fcstd"),
                value: NativeNameValue::Text(text),
            })
        })
        .flatten();
    Picked {
        target,
        context: None,
        native,
        domain: None,
        witness: None,
        resolved: None,
    }
}

fn ordered_selection(picks: Vec<Picked>) -> Option<OrderedSelection> {
    Some(Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
}

fn set_selection(picks: Vec<Picked>) -> Option<SetSelection> {
    Some(Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
}

fn emit_parameters(
    out: &mut Out<'_>,
    props: &[&PropertyRecord],
    naming: &ParameterNaming<'_>,
    owner: &cadmpeg_ir::process::groups::ProcessOwner,
    unstated: &mut bool,
) -> Result<(), CodecError> {
    let Out { ir, losses } = out;
    let ParameterNaming {
        skip,
        class,
        object_key,
        prefix,
    } = *naming;
    let expressions = expression_map(prop(props, "ExpressionEngine"));
    for property in props {
        if unreadable(property) {
            give(
                losses,
                format!("{object_key} property {} is unreadable", property.name),
            );
            *unstated = true;
            continue;
        }
        if skip.contains(&property.name) || structural_names().contains(&property.name) {
            continue;
        }
        let parameter_name = format!("{prefix}{}", property.name);
        if let Some(expression) = expressions.get(&property.name) {
            let (kind, value) = cached_value(property);
            push_parameter(
                ir,
                object_key,
                &parameter_name,
                owner.clone(),
                kind,
                expression_definition(expression),
                value,
            )?;
            continue;
        }
        if let Some((kind, value)) = parameter_value(property, class) {
            push_parameter(
                ir,
                object_key,
                &parameter_name,
                owner.clone(),
                kind,
                text_definition(),
                Some(value),
            )?;
            continue;
        }
        if property.type_name.contains("Link") {
            let ids = links_of(Some(property));
            if !ids.is_empty() {
                push_parameter(
                    ir,
                    object_key,
                    &parameter_name,
                    owner.clone(),
                    Some(ValueKind::Text),
                    text_definition(),
                    Some(ParameterValue::Text(ids.join("\n"))),
                )?;
                continue;
            }
        }
        if !property.values().is_empty() && !container_only(property) {
            give(
                losses,
                format!("{object_key} property {} is not read", property.name),
            );
            *unstated = true;
        }
    }
    Ok(())
}

fn parameter_value(
    property: &PropertyRecord,
    class: &str,
) -> Option<(Option<ValueKind>, ParameterValue)> {
    if property.type_name.contains("Bool") {
        return bool_of(Some(property))
            .map(|value| (Some(ValueKind::Boolean), ParameterValue::Boolean(value)));
    }
    if property.type_name.contains("Enumeration") {
        return match enumeration(property, property_enum_list(class, &property.name)) {
            Some(EnumText::Text(text)) => Some((Some(ValueKind::Text), ParameterValue::Text(text))),
            Some(EnumText::Index(index)) => {
                Some((Some(ValueKind::Integer), ParameterValue::Integer(index)))
            }
            None => None,
        };
    }
    if property.type_name.contains("StringList") || property.type_name.contains("String") {
        let text = string_list(property).join("\n");
        if text.is_empty() {
            return None;
        }
        return Some((Some(ValueKind::Text), ParameterValue::Text(text)));
    }
    if property.type_name.contains("Percent") {
        return number(Some(property))
            .and_then(FiniteReal::new)
            .map(|number| (None, ParameterValue::Number(number)));
    }
    if property.type_name.contains("Angle") {
        return number(Some(property))
            .map(|degrees| degrees * std::f64::consts::PI / 180.0)
            .and_then(FiniteReal::new)
            .map(|number| {
                (
                    Some(ValueKind::Quantity(Quantity::ANGLE)),
                    ParameterValue::Number(number),
                )
            });
    }
    if property.type_name.contains("Speed") {
        return number(Some(property))
            .and_then(FiniteReal::new)
            .map(|number| {
                (
                    Some(ValueKind::Quantity(Quantity::of(1, 0, 0, -1))),
                    ParameterValue::Number(number),
                )
            });
    }
    if property.type_name.contains("Length") || property.type_name.contains("Distance") {
        return number(Some(property))
            .and_then(FiniteReal::new)
            .map(|number| {
                (
                    Some(ValueKind::Quantity(Quantity::LENGTH)),
                    ParameterValue::Number(number),
                )
            });
    }
    if property.type_name.contains("Integer") {
        return integer(Some(property))
            .map(|value| (Some(ValueKind::Integer), ParameterValue::Integer(value)));
    }
    number(Some(property))
        .and_then(FiniteReal::new)
        .map(|number| (None, ParameterValue::Number(number)))
        .or_else(|| {
            let text = text_of(Some(property))?;
            (!text.is_empty()).then_some((Some(ValueKind::Text), ParameterValue::Text(text)))
        })
}

fn cached_value(property: &PropertyRecord) -> (Option<ValueKind>, Option<ParameterValue>) {
    parameter_value(property, "").map_or((None, None), |(kind, value)| (kind, Some(value)))
}

fn length_dimension(
    ir: &mut cadmpeg_ir::document::CadIr,
    property: Option<&PropertyRecord>,
    expression: Option<&str>,
    object_key: &str,
    owner: &cadmpeg_ir::process::groups::ProcessOwner,
    name: &str,
) -> Result<Option<ProcessDimension<Length>>, CodecError> {
    let Some(property) = property else {
        return Ok(None);
    };
    let cache = number(Some(property)).and_then(Length::new);
    if let Some(expression) = expression {
        push_parameter(
            ir,
            object_key,
            name,
            owner.clone(),
            Some(ValueKind::Quantity(Quantity::LENGTH)),
            expression_definition(expression),
            cache.and_then(|length| FiniteReal::new(length.get()).map(ParameterValue::Number)),
        )?;
        let id = parameter_id(object_key, name)?;
        return Ok(Some(Dimension::Parameter(ParamRef::Process(id))));
    }
    Ok(cache.map(lit))
}

fn push_parameter(
    ir: &mut cadmpeg_ir::document::CadIr,
    object_key: &str,
    name: &str,
    owner: cadmpeg_ir::process::groups::ProcessOwner,
    kind: Option<ValueKind>,
    definition: cadmpeg_ir::process::groups::ProcessDefinition,
    value: Option<ParameterValue>,
) -> Result<(), CodecError> {
    let id = parameter_id(object_key, name)?;
    if ir
        .process
        .parameters
        .iter()
        .any(|parameter| parameter.id == id)
    {
        return Ok(());
    }
    let name = required_text(name)?;
    ir.process
        .parameters
        .push(cadmpeg_ir::process::groups::ProcessParameter {
            id,
            owner,
            name,
            kind,
            definition,
            value,
            native_ref: None,
        });
    Ok(())
}

fn parameter_id(object_key: &str, name: &str) -> Result<ProcessParameterId, CodecError> {
    let encoded = cadmpeg_ir::ids::IdentityKey::encode_segment(name);
    ProcessParameterId::mint(format!("fcstd:process:parameter#{object_key}/{encoded}"))
        .map_err(CodecError::malformed)
}

fn expression_definition(expression: &str) -> cadmpeg_ir::process::groups::ProcessDefinition {
    cadmpeg_ir::process::groups::ProcessDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::FreeCad,
        tokens: vec![ExpressionToken::Text(expression.to_owned())],
        unplaced: Vec::new(),
    })
}

fn text_definition() -> cadmpeg_ir::process::groups::ProcessDefinition {
    cadmpeg_ir::process::groups::ProcessDefinition::Computed
}

fn cut_mode(
    property: Option<&PropertyRecord>,
    class: &str,
    out: &mut Out<'_>,
    object_key: &str,
    owner: &cadmpeg_ir::process::groups::ProcessOwner,
    name: &str,
    unstated: &mut bool,
) -> Result<Option<Choice<CutMode>>, CodecError> {
    let Out { ir, losses } = out;
    let Some(property) = property else {
        return Ok(None);
    };
    match enumeration(property, cut_mode_list(class)) {
        Some(EnumText::Text(text)) => Ok(Some(chosen(match text.as_str() {
            "Climb" => CutMode::Climb,
            "Conventional" => CutMode::Conventional,
            "Both" => CutMode::Both,
            other => CutMode::Native(required_text(other).or_else(|_| required_text("cut"))?),
        }))),
        Some(EnumText::Index(index)) => {
            give(losses, format!("{name} cut mode index {index} has no list"));
            *unstated = true;
            push_parameter(
                ir,
                object_key,
                "CutMode",
                owner.clone(),
                Some(ValueKind::Integer),
                text_definition(),
                Some(ParameterValue::Integer(index)),
            )?;
            Ok(None)
        }
        None => Ok(None),
    }
}

fn coolant(property: Option<&PropertyRecord>) -> Option<Choice<Coolant>> {
    let property = property?;
    let text = first_raw(property)?;
    if index_text(property, &text) {
        return None;
    }
    let mode = match text.as_str() {
        "None" => Coolant::Off,
        "Flood" => Coolant::Flood,
        "Mist" => Coolant::Mist,
        "Air" => Coolant::Air,
        "ThroughTool" => Coolant::ThroughTool,
        _ => return None,
    };
    Some(chosen(mode))
}

enum JobRead {
    Absent,
    Stated(Option<JobKind>, Option<AxisClass>),
    Index(i64),
}

fn job_kind(property: Option<&PropertyRecord>) -> JobRead {
    let Some(property) = property else {
        return JobRead::Absent;
    };
    match enumeration(property, Some(&["2D", "2.5D", "Lathe", "Multiaxis"])) {
        Some(EnumText::Text(text)) => {
            let (kind, axes) = match text.as_str() {
                "2D" => (Some(JobKind::Milling), Some(AxisClass::Planar)),
                "2.5D" => (Some(JobKind::Milling), Some(AxisClass::TwoAndHalf)),
                "Lathe" => (Some(JobKind::Turning), None),
                "Multiaxis" => (Some(JobKind::Milling), Some(AxisClass::Simultaneous)),
                other => (NonBlankString::new(other).map(JobKind::Native), None),
            };
            JobRead::Stated(kind, axes)
        }
        Some(EnumText::Index(index)) => JobRead::Index(index),
        None => JobRead::Absent,
    }
}

fn machining_class(class: &str) -> Option<OperationClass> {
    Some(match class {
        "ObjectProfile" | "Profile" => OperationClass::Milling(MillingClass::Side),
        "ObjectPocket" | "Pocket" | "PocketShape" | "PathAdaptive" | "Adaptive"
        | "ObjectAdaptive" => OperationClass::Milling(MillingClass::BottomAndSide),
        "ObjectFace" | "MillFace" | "Facing" => OperationClass::Milling(MillingClass::Plane),
        "ObjectSurface" | "Surface" | "ObjectWaterline" | "Waterline" => {
            OperationClass::Milling(MillingClass::Freeform)
        }
        "ObjectEngrave" | "Engrave" => OperationClass::Engraving,
        "ObjectDeburr" | "Deburr" => OperationClass::Chamfering,
        "ObjectThreadMilling" | "ThreadMilling" => OperationClass::ThreadMilling,
        "ObjectProbing" | "Probe" => OperationClass::Probing,
        "ObjectDrilling" | "Drilling" => OperationClass::Drilling(DrillingClass::Drilling),
        _ => return None,
    })
}

fn modifier_kind(class: &str) -> Option<ModifierKind> {
    Some(match class {
        "DressupPathBoundary" | "Boundary" => ModifierKind::Boundary,
        "ObjectTagDressup" | "TagDressup" | "Tags" => ModifierKind::Tags,
        "Dogbone" | "DogboneII" | "ObjectDogbone" => ModifierKind::Dogbone,
        "Array" | "ObjectArray" => ModifierKind::Pattern,
        _ => return None,
    })
}

fn cut_mode_list(class: &str) -> Option<&'static [&'static str]> {
    match class {
        "ObjectHelix" | "Helix" | "ObjectPocket" | "Pocket" | "PocketShape" | "ObjectFace"
        | "MillFace" | "Facing" => Some(&["Climb", "Conventional"]),
        "ObjectSurface" | "Surface" | "ObjectWaterline" | "Waterline" => {
            Some(&["Conventional", "Climb"])
        }
        _ => None,
    }
}

fn property_enum_list(class: &str, property: &str) -> Option<&'static [&'static str]> {
    match (class, property) {
        ("ObjectProfile" | "Profile", "Direction") => Some(&["CW", "CCW"]),
        ("ObjectProfile" | "Profile", "Side") => Some(&["Outside", "Inside"]),
        ("ObjectProfile" | "Profile", "HandleMultipleFeatures") => {
            Some(&["Collectively", "Individually"])
        }
        ("ObjectProfile" | "Profile", "JoinType") => Some(&["Round", "Square", "Miter"]),
        ("ObjectJob" | "Job", "OrderOutputBy") => Some(&["Fixture", "Tool", "Operation"]),
        ("ObjectCustom" | "Custom", "Source") => Some(&["Text", "File"]),
        _ => None,
    }
}

fn drilling_widens(props: &[&PropertyRecord]) -> bool {
    [
        "PeckEnabled",
        "chipBreakEnabled",
        "feedRetractEnabled",
        "DwellEnabled",
    ]
    .into_iter()
    .any(|name| bool_of(prop(props, name)) == Some(true))
        || prop(props, "RetractMode").is_some()
}

fn function_class(class: &str, props: &[&PropertyRecord]) -> bool {
    match class {
        "Stop" | "ObjectStop" | "OptionalStop" | "ObjectOptionalStop" | "Comment"
        | "ObjectComment" | "Fixture" | "ObjectFixture" => true,
        "ObjectCustom" | "Custom" => prop(props, "Gcode")
            .is_some_and(|property| string_list(property).iter().any(|line| !line.is_empty())),
        _ => false,
    }
}

fn dressup_base(props: &[&PropertyRecord]) -> Option<String> {
    let base = prop(props, "Base")?;
    if base.type_name.contains("LinkSub") {
        return None;
    }
    if base.type_name == "App::PropertyLink" || base.type_name == "App::PropertyLinkGlobal" {
        return first_link(Some(base));
    }
    None
}

fn manufacturing_type(type_name: &str) -> bool {
    type_name.starts_with("Path::") || type_name.starts_with("CAM::")
}

fn is_job(class: &str) -> bool {
    matches!(class, "ObjectJob" | "Job")
}

fn is_controller(class: &str) -> bool {
    matches!(class, "ToolController" | "Controller")
}

fn is_bit(class: &str) -> bool {
    matches!(class, "ToolBit" | "Bit")
}

fn is_stock_class(class: &str) -> bool {
    matches!(
        class,
        "StockFromBase" | "StockCreateBox" | "StockCreateCylinder"
    )
}

fn cyclic_ids(edges: &HashMap<String, String>) -> HashSet<String> {
    let mut cyclic = HashSet::new();
    let mut color = HashMap::new();
    for id in edges.keys() {
        walk_cycle(id, edges, &mut color, &mut Vec::new(), &mut cyclic);
    }
    cyclic
}

fn walk_cycle(
    id: &str,
    edges: &HashMap<String, String>,
    color: &mut HashMap<String, u8>,
    stack: &mut Vec<String>,
    cyclic: &mut HashSet<String>,
) {
    match color.get(id).copied() {
        Some(2) => return,
        Some(1) => {
            if let Some(start) = stack.iter().position(|item| item == id) {
                cyclic.extend(stack[start..].iter().cloned());
            }
            return;
        }
        _ => {}
    }
    color.insert(id.to_owned(), 1);
    stack.push(id.to_owned());
    if let Some(next) = edges.get(id) {
        walk_cycle(next, edges, color, stack, cyclic);
    }
    stack.pop();
    color.insert(id.to_owned(), 2);
}

fn proxy_class(props: &[&PropertyRecord]) -> Option<String> {
    let proxy = prop(props, "Proxy")?;
    proxy.values().iter().find_map(|value| {
        value
            .attributes
            .get("class")
            .filter(|class| !class.is_empty())
            .cloned()
    })
}

fn expression_map(property: Option<&PropertyRecord>) -> HashMap<String, String> {
    let Some(property) = property else {
        return HashMap::new();
    };
    let mut map = HashMap::new();
    for value in property.values() {
        if value.tag != "Expression" {
            continue;
        }
        let Some(path) = value.attributes.get("path") else {
            continue;
        };
        let Some(expression) = value.attributes.get("expression") else {
            continue;
        };
        if expression.trim().is_empty() {
            continue;
        }
        let name = path.rsplit('.').next().unwrap_or(path);
        let name = name.trim_start_matches('.');
        if !name.is_empty() {
            map.insert(name.to_owned(), expression.clone());
        }
    }
    map
}

fn prop<'a>(props: &[&'a PropertyRecord], name: &str) -> Option<&'a PropertyRecord> {
    props.iter().copied().find(|property| property.name == name)
}

fn first_raw(property: &PropertyRecord) -> Option<String> {
    for value in property.values() {
        if matches!(
            value.tag.as_str(),
            "StringList" | "ExpressionEngine" | "LinkList" | "LinkSubList" | "LinkSubListGlobal"
        ) {
            continue;
        }
        if let Some(text) = value.attributes.get("value") {
            return Some(text.clone());
        }
        if let Some(text) = value
            .text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            return Some(text.to_owned());
        }
    }
    None
}

fn string_list(property: &PropertyRecord) -> Vec<String> {
    let strings: Vec<String> = property
        .values()
        .iter()
        .filter(|value| value.tag == "String")
        .filter_map(|value| value.attributes.get("value").cloned())
        .collect();
    if strings.is_empty() {
        first_raw(property).into_iter().collect()
    } else {
        strings
    }
}

fn text_of(property: Option<&PropertyRecord>) -> Option<String> {
    let property = property?;
    let strings = string_list(property);
    if strings.len() == 1 {
        return strings.into_iter().next();
    }
    if strings.len() > 1 {
        return Some(strings.join("\n"));
    }
    first_raw(property)
}

fn number(property: Option<&PropertyRecord>) -> Option<f64> {
    text_of(property)?
        .parse()
        .ok()
        .filter(|value: &f64| value.is_finite())
}

fn integer(property: Option<&PropertyRecord>) -> Option<i64> {
    let text = text_of(property)?;
    if let Ok(value) = text.parse::<i64>() {
        return Some(value);
    }
    let value = text.parse::<f64>().ok()?;
    (value.fract() == 0.0)
        .then(|| cadmpeg_core::convert::truncate_f64_to_i64(value))
        .flatten()
}

fn bool_of(property: Option<&PropertyRecord>) -> Option<bool> {
    crate::native::parse_bool(&text_of(property)?)
}

enum EnumText {
    Text(String),
    Index(i64),
}

fn index_text(property: &PropertyRecord, text: &str) -> bool {
    let integer_tag = property.values().iter().any(|value| value.tag == "Integer")
        || property.type_name.contains("Enumeration")
        || property.type_name.contains("Integer");
    integer_tag && !text.is_empty() && text.chars().all(|character| character.is_ascii_digit())
}

fn enumeration(property: &PropertyRecord, list: Option<&[&str]>) -> Option<EnumText> {
    let text = first_raw(property)?;
    if index_text(property, &text) {
        let index = text.parse::<usize>().ok()?;
        if let Some(list) = list {
            return Some(match list.get(index) {
                Some(item) => EnumText::Text((*item).to_owned()),
                None => EnumText::Index(i64::try_from(index).ok()?),
            });
        }
        if property.type_name.contains("Enumeration") {
            return Some(EnumText::Index(i64::try_from(index).ok()?));
        }
    }
    Some(EnumText::Text(text))
}

fn links_of(property: Option<&PropertyRecord>) -> Vec<String> {
    property
        .into_iter()
        .flat_map(PropertyRecord::links)
        .filter_map(|link| {
            link.as_ref()
                .and_then(|target| target.object().map(str::to_owned))
        })
        .collect()
}

fn first_link(property: Option<&PropertyRecord>) -> Option<String> {
    links_of(property).into_iter().next()
}

fn link_subs(property: &PropertyRecord) -> Vec<(String, Vec<String>)> {
    property
        .links()
        .iter()
        .filter_map(|link| {
            let target = link.as_ref()?;
            Some((target.object()?.to_owned(), target.subelements().to_vec()))
        })
        .collect()
}

fn transform_of(property: Option<&PropertyRecord>) -> Option<Transform> {
    placement_matrix_unreported(property?).map(crate::native::frame::FiniteFrame::transform)
}

fn speed(property: Option<&PropertyRecord>) -> Option<Feed> {
    Feed::new(number(property)?)
}

fn stock_length(property: Option<&PropertyRecord>) -> Option<ProcessDimension<Length>> {
    let length = Length::new(number(property)?)?;
    (length.get() >= 0.0).then_some(lit(length))
}

fn tool_length(
    property: Option<&PropertyRecord>,
    zero_allowed: bool,
    name: &str,
    field: &str,
    losses: &mut Vec<LossNote>,
    unstated: &mut bool,
) -> Option<ProcessDimension<Length>> {
    let property = property?;
    let value = number(Some(property))?;
    let admit = value.is_finite() && (value > 0.0 || (zero_allowed && value == 0.0));
    if !admit {
        give(losses, format!("{name} {field} is outside its range"));
        *unstated = true;
        return None;
    }
    Length::new(value).map(lit)
}

fn cutter_mapped(cutter: &Cutter, name: &str) -> bool {
    match name {
        "Diameter" => cutter.diameter.is_some(),
        "FluteLength" => cutter.flute_length.is_some(),
        "ShankDiameter" => cutter.shank_diameter.is_some(),
        "CornerRadius" => cutter.corner_radius.is_some(),
        "TipDiameter" => cutter.tip_diameter.is_some(),
        _ => false,
    }
}

fn split_output(path: &str) -> ProgramOutput {
    let split = path.rsplit_once(['/', '\\']);
    let (folder, file) = match split {
        Some((folder, file)) => (
            Some(folder.to_owned()).filter(|folder| !folder.is_empty()),
            file,
        ),
        None => (None, path),
    };
    let (filename, extension) = match file.rsplit_once('.') {
        Some((name, extension)) if !name.is_empty() && !extension.is_empty() => {
            (name, Some(extension))
        }
        _ => (file, None),
    };
    ProgramOutput {
        filename: NonBlankString::new(filename),
        folder,
        extension: extension.and_then(NonBlankString::new),
        unit: None,
    }
}

fn unaligned() -> StockPlacement {
    let side = || BoxAlignment {
        side: None,
        offset: None,
    };
    StockPlacement::Aligned([side(), side(), side()])
}

fn display_name(object: &ObjectRecord, props: &[&PropertyRecord]) -> String {
    text_of(prop(props, "Label"))
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| object.name().clone())
}

fn structural_names() -> HashSet<String> {
    [
        "Proxy",
        "Label",
        "ExpressionEngine",
        "Visibility",
        "Path",
        "Placement",
        "Group",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn unreadable(property: &PropertyRecord) -> bool {
    matches!(property.body, PropertyBody::Unreadable(_))
}

fn container_only(property: &PropertyRecord) -> bool {
    property.values().iter().all(container_value)
}

fn container_value(value: &ValueRecord) -> bool {
    matches!(
        value.tag.as_str(),
        "StringList" | "ExpressionEngine" | "LinkList" | "LinkSubList" | "LinkSubListGlobal"
    ) && !value.attributes.contains_key("value")
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn id_key(id: &str) -> &str {
    crate::native::id_key(id)
}

fn give(losses: &mut Vec<LossNote>, message: String) {
    losses.push(FreecadLossCode::ProcessOperandNotTransferred.note(message));
}

fn lit<T>(value: T) -> ProcessDimension<T> {
    Dimension::Literal(value)
}

fn chosen<T>(value: T) -> Choice<T> {
    Choice {
        value: Some(value),
        parameters: BTreeSet::new(),
    }
}

fn required_text(value: &str) -> Result<NonBlankString, CodecError> {
    NonBlankString::new(value).ok_or_else(|| CodecError::malformed("empty process text"))
}

fn native_name(value: &str) -> Result<NativeName, CodecError> {
    Ok(NativeName {
        codec: codec_id!("fcstd"),
        value: NativeNameValue::Text(required_text(value)?),
    })
}

fn blank_nc() -> NcNumbers {
    NcNumbers {
        number: None,
        length_offset: None,
        diameter_offset: None,
        turret: None,
    }
}

fn blank_cutter() -> Cutter {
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
    }
}

fn blank_output() -> ProgramOutput {
    ProgramOutput {
        filename: None,
        folder: None,
        extension: None,
        unit: None,
    }
}

fn blank_technology() -> Technology {
    Technology {
        feeds: BTreeMap::new(),
        spindle: None,
        spindle_direction: None,
        coolant: None,
        stepover: None,
        stepdown: None,
        stock_to_leave_radial: None,
        stock_to_leave_axial: None,
        tolerance: None,
        cut_mode: None,
        stepdown_rule: None,
        stepover_rule: None,
        multiple_depths: None,
        finishing_stepdown: None,
        finishing_stepover: None,
        compensation: None,
        repeat_final_pass: None,
        closed_pass_overlap: None,
        corners: None,
        roughing_passes: None,
        finishing_passes: None,
        pass_transition: None,
        reduce_feed: None,
        pass_angle: None,
        roughing_pass_count: None,
        tabs: None,
        chamfer: None,
        jet_cut: None,
        rest: None,
        helix_rise: None,
        thread_hand: None,
        thread_depth: None,
        thread_infeed_angle: None,
        angular_stepover: None,
        axial_offset: None,
        intermediate_stepdown: None,
        stepdown_count: None,
        bottom_up: None,
        turning_side: None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::process::limits::HeightRole;
    use cadmpeg_ir::process::operation::{
        GeometryRole, GeometrySource, MillingClass, ModifierKind, Operation, OperationClass,
        OperationKind, Tooling,
    };
    use cadmpeg_ir::process::setup::{
        AxisClass, JobKind, NcFunction, ProgramStep, Step, WorkOffset,
    };
    use cadmpeg_ir::process::stock::{StockPlacement, StockRule, StockShape, WcsOrientation};
    use cadmpeg_ir::process::technology::{CutMode, FeedRate, FeedRole, Spindle, SpindleDirection};
    use cadmpeg_ir::process::toolpath::ToolpathContent;
    use cadmpeg_ir::process::ProcessDimension;
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::{Codec, DecodeOptions};

    use crate::test_support::test_archive::{archive, assert_valid_document};
    use crate::FcstdCodec;

    fn document(objects: &[(&str, &str, &str)]) -> String {
        use std::fmt::Write;

        let count = objects.len();
        let mut declared = String::new();
        let mut data = String::new();
        for (index, (type_name, name, body)) in objects.iter().enumerate() {
            let id = index + 1;
            let properties = body.matches("<Property ").count();
            write!(
                declared,
                r#"<Object type="{type_name}" name="{name}" id="{id}"/>"#
            )
            .ok();
            write!(
                data,
                r#"<Object name="{name}"><Properties Count="{properties}">{body}</Properties></Object>"#
            )
            .ok();
        }
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="{count}">{declared}</Objects><ObjectData Count="{count}">{data}</ObjectData></Document>"#
        )
    }

    fn proxy(class: &str) -> String {
        format!(
            r#"<Property name="Proxy" type="App::PropertyPythonObject"><PythonObject class="{class}">proxy</PythonObject></Property>"#
        )
    }

    fn decode(document: &str, depth: DecodeDepth) -> cadmpeg_ir::DecodeResult {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions {
                    depth,
                    ..DecodeOptions::default()
                },
            )
            .expect("decode")
    }

    fn cam_document() -> String {
        let body = r#"<Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property><Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>"#;
        let bit = format!(
            r#"{}<Property name="ShapeName" type="App::PropertyString"><String value="endmill"/></Property><Property name="Diameter" type="App::PropertyLength"><Float value="6"/></Property><Property name="FluteLength" type="App::PropertyLength"><Float value="20"/></Property><Property name="Length" type="App::PropertyLength"><Float value="50"/></Property><Property name="BitBody" type="App::PropertyLink"><Link value="Body"/></Property>"#,
            proxy("ToolBit")
        );
        let controller = format!(
            r#"{}<Property name="Tool" type="App::PropertyLink"><Link value="Bit"/></Property><Property name="HorizFeed" type="App::PropertySpeed"><Float value="10"/></Property><Property name="VertFeed" type="App::PropertySpeed"><Float value="2"/></Property><Property name="SpindleSpeed" type="App::PropertyFloat"><Float value="1000"/></Property><Property name="SpindleDir" type="App::PropertyEnumeration"><String value="Forward"/></Property><Property name="ToolNumber" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property><Property name="HorizRapid" type="App::PropertySpeed"><Float value="50"/></Property>"#,
            proxy("ToolController")
        );
        let stock = format!(
            r#"{}<Property name="Length" type="App::PropertyLength"><Float value="20"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property><Property name="Height" type="App::PropertyLength"><Float value="5"/></Property><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="3" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#,
            proxy("StockCreateBox")
        );
        let profile = format!(
            r#"{}<Property name="Base" type="App::PropertyLinkSubListGlobal"><LinkSubList count="1"><Link obj="Body" sub="Face1"/></LinkSubList></Property><Property name="ClearanceHeight" type="App::PropertyDistance"><Float value="15"/></Property><Property name="SafeHeight" type="App::PropertyDistance"><Float value="10"/></Property><Property name="RetractHeight" type="App::PropertyDistance"><Float value="3"/></Property><Property name="StartDepth" type="App::PropertyDistance"><Float value="0"/></Property><Property name="FinalDepth" type="App::PropertyDistance"><Float value="-5"/></Property><Property name="StepDown" type="App::PropertyDistance"><Float value="2"/></Property><Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="StepDown" expression="2"/></ExpressionEngine></Property><Property name="Direction" type="App::PropertyEnumeration"><String value="CW"/></Property><Property name="Side" type="App::PropertyEnumeration"><String value="Outside"/></Property><Property name="StepOver" type="App::PropertyPercent"><Float value="40"/></Property><Property name="UseComp" type="App::PropertyBool"><Bool value="true"/></Property><Property name="Path" type="Path::PropertyPath"><Path value="G1 X1 Y2"/></Property><Property name="ToolController" type="App::PropertyLink"><Link value="Controller"/></Property><Property name="Comment" type="App::PropertyString"><String value="profile comment"/></Property>"#,
            proxy("ObjectProfile")
        );
        let tags = format!(
            r#"{}<Property name="Base" type="App::PropertyLink"><Link value="Profile"/></Property><Property name="Width" type="App::PropertyLength"><Float value="4"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property><Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>"#,
            proxy("ObjectTagDressup")
        );
        let slot = format!(
            r#"{}<Property name="ToolController" type="App::PropertyLink"><Link value="Controller"/></Property>"#,
            proxy("ObjectSlot")
        );
        let helix = format!(
            r#"{}<Property name="CutMode" type="App::PropertyEnumeration"><Integer value="0"/></Property><Property name="ToolController" type="App::PropertyLink"><Link value="Controller"/></Property>"#,
            proxy("ObjectHelix")
        );
        let drill = format!(
            r#"{}<Property name="PeckEnabled" type="App::PropertyBool"><Bool value="true"/></Property><Property name="ToolController" type="App::PropertyLink"><Link value="Controller"/></Property>"#,
            proxy("ObjectDrilling")
        );
        let custom = format!(
            r#"{}<Property name="Gcode" type="App::PropertyStringList"><StringList count="2"><String value="G0 X0"/><String value="G1 Y1"/></StringList></Property><Property name="Path" type="Path::PropertyPath"><Path value="G1 X9"/></Property>"#,
            proxy("ObjectCustom")
        );
        let operations = r#"<Property name="Group" type="App::PropertyLinkList"><LinkList count="5"><Link value="Tags"/><Link value="Slot"/><Link value="Helix"/><Link value="Drill"/><Link value="Custom"/></LinkList></Property>"#;
        let model = r#"<Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Clone"/></LinkList></Property>"#;
        let clone = r#"<Property name="PathResource" type="App::PropertyString"><String value="Model"/></Property><Property name="Objects" type="App::PropertyLink"><Link value="Body"/></Property>"#;
        let sheet = r#"<Property name="StartDepth" type="App::PropertyDistance"><Float value="12"/></Property>"#;
        let orphan = proxy("ObjectSlot");
        let job = format!(
            r#"{}<Property name="Operations" type="App::PropertyLink"><Link value="Operations"/></Property><Property name="Model" type="App::PropertyLink"><Link value="Model"/></Property><Property name="Stock" type="App::PropertyLink"><Link value="Stock"/></Property><Property name="SetupSheet" type="App::PropertyLink"><Link value="Sheet"/></Property><Property name="JobType" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="Fixtures" type="App::PropertyStringList"><StringList count="2"><String value="G54"/><String value="G55"/></StringList></Property><Property name="PostProcessor" type="App::PropertyString"><String value="linuxcnc"/></Property><Property name="PostProcessorOutputFile" type="App::PropertyFile"><String value="job/out.nc"/></Property><Property name="OrderOutputBy" type="App::PropertyEnumeration"><String value="Operation"/></Property><Property name="Description" type="App::PropertyString"><String value="a job"/></Property>"#,
            proxy("ObjectJob")
        );
        document(&[
            ("Part::Box", "Body", body),
            ("Part::FeaturePython", "Bit", &bit),
            ("Path::FeaturePython", "Controller", &controller),
            ("Part::FeaturePython", "Stock", &stock),
            ("Path::FeaturePython", "Profile", &profile),
            ("Path::FeaturePython", "Tags", &tags),
            ("Path::FeaturePython", "Slot", &slot),
            ("Path::FeaturePython", "Helix", &helix),
            ("Path::FeaturePython", "Drill", &drill),
            ("Path::FeaturePython", "Custom", &custom),
            ("App::DocumentObjectGroup", "Operations", operations),
            ("App::DocumentObjectGroup", "Model", model),
            ("Part::FeaturePython", "Clone", clone),
            ("App::FeaturePython", "Sheet", sheet),
            ("Path::FeaturePython", "Orphan", &orphan),
            ("Path::FeaturePython", "Job", &job),
        ])
    }

    fn operation<'a>(ir: &'a cadmpeg_ir::document::CadIr, name: &str) -> &'a Operation {
        let id = format!("fcstd:process:operation#{name}");
        ir.process
            .operations
            .iter()
            .find(|operation| operation.id.as_str() == id)
            .unwrap_or_else(|| {
                panic!(
                    "{:?}",
                    ir.process
                        .operations
                        .iter()
                        .map(|operation| operation.id.as_str())
                        .collect::<Vec<_>>()
                )
            })
    }

    #[test]
    fn a_job_states_its_setup_tools_and_operations() {
        let decoded = decode(&cam_document(), DecodeDepth::Design);
        let ir = decoded.ir();
        assert!(ir.scope().process);
        assert_valid_document(ir);
        let setup = &ir.process.setups[0];
        assert!(matches!(
            setup.job.as_ref().and_then(|job| job.value.as_ref()),
            Some(JobKind::Milling)
        ));
        assert_eq!(setup.axes, Some(AxisClass::TwoAndHalf));
        assert!(matches!(
            setup
                .wcs
                .orientation
                .as_ref()
                .and_then(|orientation| orientation.value.as_ref()),
            Some(WcsOrientation::Model)
        ));
        assert!(setup.wcs.placement.is_none());
        assert_eq!(setup.work_offsets.len(), 1);
        assert!(matches!(
            setup.work_offsets[0].value,
            Some(WorkOffset::Number(number)) if number.get() == 1
        ));
        assert!(setup.unstated.is_some());
        match setup.stock.as_ref().and_then(|stock| stock.value.as_ref()) {
            Some(StockRule::Fixed {
                shape: StockShape::Box { size },
                placement: StockPlacement::Transform(transform),
            }) => {
                assert_eq!(
                    size[0].as_ref().and_then(length_of).map(Length::get),
                    Some(20.0)
                );
                assert_eq!(
                    size[1].as_ref().and_then(length_of).map(Length::get),
                    Some(10.0)
                );
                assert_eq!(
                    size[2].as_ref().and_then(length_of).map(Length::get),
                    Some(5.0)
                );
                assert_ne!(transform, &Transform::identity());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(setup.workpieces.len(), 1);
        let program = &ir.process.programs[0];
        assert!(matches!(program.steps.as_slice(), [ProgramStep::Setup(_)]));
        assert_eq!(
            program.post.as_ref().map(NonBlankString::as_str),
            Some("linuxcnc")
        );
        assert_eq!(program.output.folder.as_deref(), Some("job"));
        assert_eq!(
            program.output.filename.as_ref().map(NonBlankString::as_str),
            Some("out")
        );
        assert_eq!(
            program
                .output
                .extension
                .as_ref()
                .map(NonBlankString::as_str),
            Some("nc")
        );
        assert!(program.unstated.is_none());
        let tool = &ir.process.tools[0];
        assert_eq!(
            tool.cutter
                .diameter
                .as_ref()
                .and_then(length_of)
                .map(Length::get),
            Some(6.0)
        );
        assert_eq!(
            tool.cutter
                .flute_length
                .as_ref()
                .and_then(length_of)
                .map(Length::get),
            Some(20.0)
        );
        assert!(tool.cutter.overall_length.is_none());
        assert!(tool.unstated.is_some());
        assert!(ir.process.parameters.iter().any(|parameter| parameter.name.as_str() == "Length"
            && matches!(parameter.value, Some(ParameterValue::Number(number)) if number.get() == 50.0)));
        let preset = &ir.process.presets[0];
        assert!(preset.unstated.is_none());
        assert!(matches!(preset.nc.number, Some(Dimension::Literal(3))));
        assert!(
            matches!(preset.technology.feeds.get(&FeedRole::Cutting), Some(FeedRate::PerTime(Dimension::Literal(feed))) if feed.get() == 10.0)
        );
        assert!(
            matches!(preset.technology.feeds.get(&FeedRole::Plunge), Some(FeedRate::PerTime(Dimension::Literal(feed))) if feed.get() == 2.0)
        );
        assert!(
            matches!(preset.technology.spindle, Some(Spindle::Rotation(Dimension::Literal(speed))) if (speed.get() - 1000.0 * std::f64::consts::PI / 30.0).abs() < 1e-9)
        );
        assert!(matches!(
            preset
                .technology
                .spindle_direction
                .as_ref()
                .and_then(|direction| direction.value),
            Some(SpindleDirection::Clockwise)
        ));
        assert!(ir
            .process
            .parameters
            .iter()
            .any(|parameter| parameter.name.as_str() == "HorizRapid"));
        let profile = operation(ir, "Profile");
        assert!(matches!(
            profile.kind,
            OperationKind::Machining {
                class: OperationClass::Milling(MillingClass::Side),
                ..
            }
        ));
        assert!(profile.unstated.is_none());
        assert_eq!(profile.comment.as_deref(), Some("profile comment"));
        assert!(profile.technology.stepover.is_none());
        assert!(matches!(
            profile.technology.stepdown,
            Some(Dimension::Parameter(_))
        ));
        assert_eq!(
            profile
                .heights
                .get(&HeightRole::Clearance)
                .and_then(|height| height.offset.as_ref())
                .and_then(length_of)
                .map(Length::get),
            Some(15.0)
        );
        assert_eq!(
            profile
                .heights
                .get(&HeightRole::Retract)
                .and_then(|height| height.offset.as_ref())
                .and_then(length_of)
                .map(Length::get),
            Some(10.0)
        );
        assert_eq!(
            profile
                .heights
                .get(&HeightRole::Bottom)
                .and_then(|height| height.offset.as_ref())
                .and_then(length_of)
                .map(Length::get),
            Some(-5.0)
        );
        assert!(matches!(profile.tooling, Some(Tooling::Preset(_))));
        let GeometrySource::Selection(selections) = &profile.geometry[0].source else {
            panic!("{:?}", profile.geometry);
        };
        assert_eq!(profile.geometry[0].role, GeometryRole::Machine);
        assert_eq!(selections[0].workpiece, Some(0));
        let tags = operation(ir, "Tags");
        assert!(matches!(
            tags.kind,
            OperationKind::Modifier { modifier: ModifierKind::Tags, ref inputs } if inputs.len() == 1
        ));
        assert!(matches!(tags.tooling, Some(Tooling::Preset(_))));
        assert!(tags.technology.tabs.is_none());
        let slot = operation(ir, "Slot");
        assert!(matches!(
            slot.kind,
            OperationKind::Machining {
                class: OperationClass::Unclassified,
                ..
            }
        ));
        assert!(slot.unstated.is_none());
        let helix = operation(ir, "Helix");
        assert!(matches!(
            helix
                .technology
                .cut_mode
                .as_ref()
                .and_then(|mode| mode.value.as_ref()),
            Some(CutMode::Climb)
        ));
        let drill = operation(ir, "Drill");
        assert!(matches!(
            drill.kind,
            OperationKind::Machining {
                class: OperationClass::Unclassified,
                ..
            }
        ));
        assert!(drill.unstated.is_some());
        assert!(ir
            .process
            .operations
            .iter()
            .all(|operation| !operation.id.as_str().ends_with("#Orphan")));
        assert!(
            matches!(setup.steps[4], Step::Function(ref step) if matches!(&step.function, NcFunction::Code(code) if code == "G0 X0\nG1 Y1"))
        );
        let toolpath = &ir.process.toolpaths[0];
        assert!(
            matches!(&toolpath.content, ToolpathContent::Native(name) if name.as_str() == "Path::PropertyPath")
        );
        let wire = serde_json::to_string(&toolpath.content).expect("toolpath");
        assert!(!wire.contains("G1"));
        assert!(ir.process.parameters.iter().any(|parameter| parameter.name.as_str() == "StepOver"
            && matches!(parameter.value, Some(ParameterValue::Number(number)) if number.get() == 40.0)
            && parameter.kind.is_none()));
        assert!(ir
            .process
            .parameters
            .iter()
            .any(|parameter| parameter.name.as_str() == "SetupSheet.StartDepth"));
        let messages = decoded
            .report()
            .losses
            .iter()
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(messages.contains("G55"));
        assert!(messages.contains("Orphan"));
        assert!(messages.contains("cycle"));
        assert!(messages.contains("Path::PropertyPath"));
        assert!(messages.contains("solid"));
    }

    fn length_of(dimension: &ProcessDimension<Length>) -> Option<Length> {
        match dimension {
            Dimension::Literal(length) => Some(*length),
            _ => None,
        }
    }

    #[test]
    fn cylinder_stock_keeps_radius_out_of_diameter() {
        let stock = format!(
            r#"{}<Property name="Radius" type="App::PropertyLength"><Float value="4"/></Property><Property name="Height" type="App::PropertyLength"><Float value="12"/></Property><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#,
            proxy("StockCreateCylinder")
        );
        let job = format!(
            r#"{}<Property name="Stock" type="App::PropertyLink"><Link value="Stock"/></Property>"#,
            proxy("ObjectJob")
        );
        let decoded = decode(
            &document(&[
                (
                    "Part::Box",
                    "Body",
                    r#"<Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property>"#,
                ),
                ("Part::FeaturePython", "Stock", &stock),
                ("Path::FeaturePython", "Job", &job),
            ]),
            DecodeDepth::Design,
        );
        let ir = decoded.ir();
        assert!(ir.scope().process);
        assert_valid_document(ir);
        let setup = &ir.process.setups[0];
        assert!(setup.unstated.is_some());
        match setup.stock.as_ref().and_then(|stock| stock.value.as_ref()) {
            Some(StockRule::Fixed {
                shape: StockShape::Cylinder { diameter, length },
                placement: StockPlacement::Transform(transform),
            }) => {
                assert!(diameter.is_none());
                assert_eq!(
                    length.as_ref().and_then(length_of).map(Length::get),
                    Some(12.0)
                );
                assert_eq!(transform, &Transform::identity());
            }
            other => panic!("{other:?}"),
        }
        assert!(ir.process.parameters.iter().any(|parameter| parameter.name.as_str() == "Radius"
            && matches!(parameter.value, Some(ParameterValue::Number(number)) if number.get() == 4.0)));
    }

    #[test]
    fn geometry_depth_charges_manufacturing_it_does_not_read() {
        let decoded = decode(&cam_document(), DecodeDepth::Geometry);
        let ir = decoded.ir();
        assert!(!ir.scope().process);
        assert!(ir.process.setups.is_empty());
        assert!(ir.process.operations.is_empty());
        assert!(decoded.report().losses.iter().any(|loss| {
            loss.code.to_string() == "decode/depth.not-delivered"
                && loss.message.contains("process")
        }));
    }

    #[test]
    fn a_document_without_cam_leaves_process_unset() {
        let decoded = decode(
            &document(&[(
                "Part::Box",
                "Body",
                r#"<Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property>"#,
            )]),
            DecodeDepth::Design,
        );
        assert!(!decoded.ir().scope().process);
        assert!(decoded.ir().process.setups.is_empty());
        assert!(decoded.report().losses.iter().all(|loss| {
            let code = loss.code.to_string();
            !code.contains("process")
        }));
    }

    #[test]
    fn a_job_with_no_design_body_is_not_a_setup() {
        let decoded = decode(
            &document(&[("Path::FeaturePython", "Job", &proxy("ObjectJob"))]),
            DecodeDepth::Design,
        );
        let ir = decoded.ir();
        assert!(ir.process.setups.is_empty());
        assert!(ir.process.operations.is_empty());
        assert!(!ir.scope().process);
        assert_valid_document(ir);
        assert!(decoded.report().losses.iter().any(|loss| {
            loss.message.contains("design body")
                && loss.code
                    == crate::loss::FreecadLossCode::ProcessOperandNotTransferred
                        .note("")
                        .code
        }));
    }

    #[test]
    fn a_controller_without_a_bit_is_an_unstated_tool() {
        let controller = proxy("ToolController");
        let decoded = decode(
            &document(&[("Path::FeaturePython", "Toolpath", &controller)]),
            DecodeDepth::Design,
        );
        let ir = decoded.ir();
        assert!(ir.scope().process);
        assert_valid_document(ir);
        assert_eq!(ir.process.tools.len(), 1);
        assert!(ir.process.tools[0].unstated.is_some());
        assert_eq!(ir.process.presets.len(), 1);
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("tool bit")));
    }
}
