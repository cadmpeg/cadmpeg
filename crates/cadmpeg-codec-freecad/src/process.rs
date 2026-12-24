// SPDX-License-Identifier: Apache-2.0
//! Manufacturing records a `FreeCAD` CAM job stores on `Path::` and `CAM::` objects.
//!
//! The property names and enumeration items are the CAM workbench's. A stored
//! path stays a native toolpath. This module does not decode G-code motions.

mod modifier;
mod operation;
mod parameter;
mod selection;
mod source;
mod stock;
mod tool;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec_id;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ProgramId, SetupId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::process::groups::ProcessOwner;
use cadmpeg_ir::process::setup::{
    AxisClass, FunctionStep, JobKind, NcFunction, Program, ProgramOutput, ProgramStep, Setup, Step,
    WorkOffset,
};
use cadmpeg_ir::process::stock::{Wcs, WcsOrientation, WcsOrigin};
use cadmpeg_ir::process::technology::Technology;
use cadmpeg_ir::process::{Choice, ProcessDimension};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;

use crate::loss::FreecadLossCode;
use crate::native::{id_key, EntryRecord, ObjectRecord, PropertyRecord};
use operation::operation_id;
use parameter::{Fields, Owner, Parameters};
use source::Graph;

/// Whether the document stores a CAM object. A `Path::Feature` with no proxy
/// is a stored path, not a job or an operation.
pub(crate) fn holds_manufacturing(objects: &[ObjectRecord], properties: &[PropertyRecord]) -> bool {
    let typed = objects
        .iter()
        .filter(|object| source::path_type(object))
        .map(ObjectRecord::id)
        .collect::<HashSet<_>>();
    properties.iter().any(|property| {
        property.name == "Proxy"
            && typed.contains(&property.owner)
            && source::proxy_class(property).is_some()
    })
}

/// The function steps, by the class names of the workbench.
fn is_function(class: &str) -> bool {
    matches!(class, "Stop" | "Comment" | "Fixture")
}

fn is_job(class: &str) -> bool {
    class == "ObjectJob"
}

/// Reads jobs, tools, and operations into `ir.process`. Returns the objects
/// whose expression bindings it reads: a record or a parameter holds each, or a
/// loss names it.
///
/// A design-depth caller has already projected design features, so a pick can
/// name one. Geometry depth does not call this.
pub(crate) fn project(
    ir: &mut CadIr,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
    losses: &mut Vec<LossNote>,
) -> Result<HashSet<String>, CodecError> {
    if !holds_manufacturing(objects, properties) {
        return Ok(HashSet::new());
    }
    let mut parameters = Parameters::new(Graph::new(ir, objects, properties, entries), ir);
    let scope = crate::product::document_definition_id()?;
    let scoped = ir.design.scopes.iter().any(|item| item.definition == scope);
    let mut bits = BTreeMap::new();
    let mut controllers = Vec::new();
    let mut steps = Steps::default();
    let mut jobs = Vec::new();
    for object in objects {
        let Some(class) = parameters.graph.path_class(object) else {
            continue;
        };
        if is_job(class.name) {
            if scoped {
                jobs.push(Job::claim(&mut parameters, &mut steps, object)?);
            } else {
                give(
                    &mut parameters,
                    object,
                    "the document has no design body, so the job is not a setup",
                );
            }
        } else if tool::is_controller(class.name) {
            parameters.own(
                object,
                Owner::Record {
                    owner: ProcessOwner::Preset(tool::preset_id(object)?),
                    prefix: String::new(),
                },
            );
            controllers.push(object);
            if let Some(bit) = parameters.graph.link(object, "Tool") {
                parameters.own(
                    bit,
                    Owner::Record {
                        owner: ProcessOwner::Tool(tool::tool_id(bit)?),
                        prefix: String::new(),
                    },
                );
                bits.insert(bit.id().as_str(), bit);
            }
        }
    }
    parameters.find_references();
    for controller in controllers {
        tool::read_controller(ir, &mut parameters, controller)?;
    }
    for bit in bits.into_values() {
        tool::read_bit(ir, &mut parameters, bit)?;
    }
    for job in jobs {
        job.read(ir, &mut parameters, &steps, &scope)?;
    }
    for object in objects {
        let Some(class) = parameters.graph.path_class(object) else {
            continue;
        };
        if scoped
            && !is_job(class.name)
            && !tool::is_controller(class.name)
            && !steps.claimed.contains_key(object.id().as_str())
        {
            give(&mut parameters, object, "the step is in no job");
        }
    }
    let read = parameters.read_expressions();
    let (held, notes) = parameters.finish();
    ir.process.parameters.extend(held);
    losses.extend(notes);
    Ok(read)
}

/// The most groups, or modifiers, that nest in one another. A group is three
/// levels of the 128 that a document may nest.
const DEPTH: usize = 32;

/// A step of a job's operation list.
enum StepRef<'a> {
    Operation(&'a ObjectRecord),
    Function(&'a ObjectRecord),
    Folder(String, Vec<StepRef<'a>>),
}

/// The operations whose path a modifier takes.
struct Inputs<'a> {
    operations: Vec<&'a ObjectRecord>,
    /// An input is no operation of the modifier's setup.
    lost: bool,
}

/// The steps that jobs have claimed.
#[derive(Default)]
struct Steps<'a> {
    /// The job of each step.
    claimed: HashMap<&'a str, &'a str>,
    /// The inputs of each modifier.
    inputs: HashMap<&'a str, Inputs<'a>>,
}

/// The objects an operation takes the path of, where it is a modifier: one
/// whose `Base` links whole objects.
fn inputs<'a>(graph: &Graph<'a>, object: &ObjectRecord) -> Option<Vec<&'a ObjectRecord>> {
    let base = graph.names.property(object, "Base")?;
    let whole = base.type_name.starts_with("App::PropertyLink")
        && !base.type_name.starts_with("App::PropertyLinkSub");
    whole.then(|| graph.links(object, "Base"))
}

impl<'a> Steps<'a> {
    /// Claims the operation and its inputs for the job, inputs first. An
    /// operation is in one setup, and takes no path that takes its own.
    fn claim(
        &mut self,
        parameters: &mut Parameters<'a>,
        job: &'a ObjectRecord,
        object: &'a ObjectRecord,
        operations: &mut Vec<&'a ObjectRecord>,
        open: &mut Vec<&'a str>,
    ) -> Result<bool, CodecError> {
        if let Some(claimed) = self.claimed.get(object.id().as_str()) {
            return Ok(*claimed == job.id().as_str() && !open.contains(&object.id().as_str()));
        }
        let Some(class) = parameters.graph.path_class(object) else {
            return Ok(false);
        };
        if is_job(class.name) || tool::is_controller(class.name) || is_function(class.name) {
            return Ok(false);
        }
        if open.len() >= DEPTH {
            return Ok(false);
        }
        self.claimed.insert(object.id(), job.id());
        let owner = ProcessOwner::Operation(operation_id(object)?);
        parameters.own(
            object,
            Owner::Record {
                owner: owner.clone(),
                prefix: String::new(),
            },
        );
        if let Some(targets) = inputs(&parameters.graph, object) {
            open.push(object.id());
            let mut taken = Inputs {
                operations: Vec::new(),
                lost: targets.is_empty(),
            };
            for target in targets {
                if self.claim(parameters, job, target, operations, open)? {
                    taken.operations.push(target);
                } else {
                    taken.lost = true;
                }
            }
            open.pop();
            self.inputs.insert(object.id(), taken);
            if let Some(stock) = parameters.graph.link(object, "Stock") {
                parameters.own(
                    stock,
                    Owner::Record {
                        owner,
                        prefix: format!("{}.", stock.name()),
                    },
                );
            }
        }
        operations.push(object);
        Ok(true)
    }

    fn list(
        &mut self,
        parameters: &mut Parameters<'a>,
        job: &mut Job<'a>,
        objects: Vec<&'a ObjectRecord>,
        folders: &mut Vec<&'a str>,
        depth: usize,
    ) -> Result<Vec<StepRef<'a>>, CodecError> {
        let mut steps = Vec::new();
        for object in objects {
            let class = parameters.graph.path_class(object);
            if object.type_name.starts_with("App::DocumentObjectGroup") {
                if folders.contains(&object.id().as_str()) {
                    continue;
                }
                if depth >= DEPTH {
                    job.refuse(parameters, object, "the group nests past the limit");
                    continue;
                }
                folders.push(object.id());
                let members = parameters.graph.links(object, "Group");
                let members = self.list(parameters, job, members, folders, depth + 1)?;
                steps.push(StepRef::Folder(
                    parameters.graph.label(object).to_owned(),
                    members,
                ));
                continue;
            }
            if class.is_some_and(|class| is_function(class.name)) {
                if self.claimed.contains_key(object.id().as_str()) {
                    job.refuse(parameters, object, "the step is in two places");
                    continue;
                }
                self.claimed.insert(object.id(), job.object.id());
                parameters.own(
                    object,
                    Owner::Record {
                        owner: ProcessOwner::Setup(job.setup.clone()),
                        prefix: format!("{}.", object.name()),
                    },
                );
                steps.push(StepRef::Function(object));
                continue;
            }
            let compound = !parameters.graph.links(object, "Group").is_empty();
            let mut operations = std::mem::take(&mut job.operations);
            let admitted = !compound
                && self.claim(
                    parameters,
                    job.object,
                    object,
                    &mut operations,
                    &mut Vec::new(),
                )?;
            job.operations = operations;
            if admitted {
                steps.push(StepRef::Operation(object));
            } else {
                job.refuse(
                    parameters,
                    object,
                    "the operation list holds an object that is no operation of this job alone",
                );
            }
        }
        Ok(steps)
    }
}

/// A job: one setup, and the program that outputs it.
struct Job<'a> {
    object: &'a ObjectRecord,
    setup: SetupId,
    program: ProgramId,
    steps: Vec<StepRef<'a>>,
    /// The operations, each after its inputs.
    operations: Vec<&'a ObjectRecord>,
    /// The setup sheet, the stock, and the clones that no other job holds.
    held: HashSet<&'a str>,
    unstated: bool,
}

impl<'a> Job<'a> {
    fn claim(
        parameters: &mut Parameters<'a>,
        steps: &mut Steps<'a>,
        object: &'a ObjectRecord,
    ) -> Result<Self, CodecError> {
        let key = id_key(object.id());
        let mut job = Job {
            object,
            setup: SetupId::mint(format!("fcstd:process:setup#{key}"))
                .map_err(CodecError::malformed)?,
            program: ProgramId::mint(format!("fcstd:process:program#{key}"))
                .map_err(CodecError::malformed)?,
            steps: Vec::new(),
            operations: Vec::new(),
            held: HashSet::new(),
            unstated: false,
        };
        parameters.own(
            object,
            Owner::Job {
                setup: job.setup.clone(),
                program: job.program.clone(),
            },
        );
        let mut resources = parameters.graph.links(object, "SetupSheet");
        resources.extend(parameters.graph.links(object, "Stock"));
        resources.extend(stock::models(parameters, object));
        for resource in resources {
            let owner = Owner::Record {
                owner: ProcessOwner::Setup(job.setup.clone()),
                prefix: format!("{}.", resource.name()),
            };
            if parameters.own(resource, owner) {
                job.held.insert(resource.id());
            }
        }
        if let Some(group) = parameters.graph.link(object, "Operations") {
            let listed = parameters.graph.links(group, "Group");
            job.steps = steps.list(parameters, &mut job, listed, &mut Vec::new(), 0)?;
        }
        Ok(job)
    }

    fn refuse(&mut self, parameters: &mut Parameters<'a>, object: &ObjectRecord, detail: &str) {
        self.unstated = true;
        give(parameters, object, detail);
    }

    /// Reads the values of a setup sheet, a stock, or a clone that the job
    /// alone holds.
    fn rest(&self, fields: &mut Fields<'_, 'a>) {
        if self.held.contains(fields.object.id().as_str()) {
            fields.rest();
        } else {
            fields.charge("another job holds the values of an object that two jobs share");
        }
    }

    fn read(
        mut self,
        ir: &mut CadIr,
        parameters: &mut Parameters<'a>,
        steps: &Steps<'a>,
        scope: &ProductDefinitionId,
    ) -> Result<(), CodecError> {
        if let Some(sheet) = parameters.graph.link(self.object, "SetupSheet") {
            let mut fields = Fields::new(parameters, sheet);
            self.rest(&mut fields);
            self.unstated |= fields.unstated;
        }
        let models = stock::models(parameters, self.object);
        let mut unstated = self.unstated;
        let workpieces = stock::workpieces(
            parameters,
            &models,
            &mut |fields| self.rest(fields),
            &mut unstated,
        );
        let stock = match parameters.graph.link(self.object, "Stock") {
            Some(stock) => {
                let mut fields = Fields::new(parameters, stock);
                let rule = stock::stock(&mut fields);
                self.rest(&mut fields);
                unstated |= fields.unstated;
                rule
            }
            None => None,
        };
        for object in &self.operations {
            if let Some(class) = parameters.graph.path_class(object) {
                operation::read(
                    ir,
                    parameters,
                    &workpieces,
                    object,
                    class,
                    steps.inputs.get(object.id().as_str()),
                )?;
            }
        }
        let listed = read_steps(parameters, &self.steps, &mut unstated)?;
        let name = parameters.graph.label(self.object).to_owned();
        let mut fields = Fields::new(parameters, self.object);
        for link in ["Model", "Operations", "SetupSheet", "Stock", "Tools"] {
            fields.take(link);
        }
        let (job, axes) = job_type(&mut fields);
        let work_offsets = work_offsets(&mut fields);
        let mut post = None;
        if !fields.driven("PostProcessor") {
            post = fields.option("PostProcessor").and_then(NonBlankString::new);
            if post.is_some() {
                fields.take("PostProcessor");
            }
        }
        let mut output = blank_output();
        if !fields.driven("PostProcessorOutputFile") {
            if let Some(path) = fields.text("PostProcessorOutputFile") {
                if !path.contains('%') {
                    output = split_output(path);
                    fields.take("PostProcessorOutputFile");
                }
            }
        }
        fields.rest();
        unstated |= fields.unstated;
        ir.process.setups.push(Setup {
            id: self.setup.clone(),
            scope: scope.clone(),
            name: Some(name.clone()),
            job,
            axes,
            steps: listed,
            workpieces: workpieces.setups,
            fixtures: None,
            stock: stock.map(chosen),
            wcs: Wcs {
                orientation: Some(chosen(WcsOrientation::Model)),
                origin: Some(chosen(WcsOrigin::ModelOrigin)),
                placement: None,
            },
            work_offsets,
            machine: None,
            unstated: unstated.then_some(Unstated::Members),
            native_ref: native_record_id(self.object.id().clone()),
        });
        ir.process.programs.push(Program {
            id: self.program,
            name: Some(name),
            steps: vec![ProgramStep::Setup(self.setup)],
            post,
            machine: None,
            output,
            unstated: None,
            native_ref: native_record_id(self.object.id().clone()),
        });
        Ok(())
    }
}

/// The job's kind and the motion it is programmed for. A new job stores `2D`
/// whatever its operations move, so `2D` states no motion.
fn job_type(fields: &mut Fields<'_, '_>) -> (Option<Choice<JobKind>>, Option<AxisClass>) {
    let Some(option) = fields.option("JobType") else {
        return (None, None);
    };
    let (kind, axes) = match option {
        "2D" => (Some(JobKind::Milling), None),
        "2.5D" => (Some(JobKind::Milling), Some(AxisClass::TwoAndHalf)),
        "Multiaxis" => (Some(JobKind::Milling), Some(AxisClass::Simultaneous)),
        "Lathe" => (Some(JobKind::Turning), None),
        _ => (None, None),
    };
    let axes = axes.filter(|_| !fields.driven("JobType"));
    let parameters = fields.held(&["JobType"]);
    let kind = (kind.is_some() || !parameters.is_empty()).then_some(Choice {
        value: kind,
        parameters,
    });
    (kind, axes)
}

/// The work offset of a fixture's G code: G54 is the first.
fn work_offset(code: &str) -> Option<WorkOffset> {
    let number = match code.strip_prefix("G59.") {
        Some(tenth) => 6 + tenth.parse::<u32>().ok().filter(|n| (1..=9).contains(n))?,
        None => {
            code.strip_prefix('G')?
                .parse::<u32>()
                .ok()
                .filter(|n| (54..=59).contains(n))?
                - 53
        }
    };
    NonZeroU32::new(number).map(WorkOffset::Number)
}

fn work_offsets(fields: &mut Fields<'_, '_>) -> Vec<Choice<WorkOffset>> {
    let codes = fields
        .property("Fixtures")
        .map_or_else(Vec::new, source::strings);
    let offsets = codes
        .iter()
        .filter_map(|code| work_offset(code).map(chosen))
        .collect::<Vec<_>>();
    if offsets.len() == codes.len() {
        fields.take("Fixtures");
    } else {
        fields.charge("Fixtures holds a code that is no work offset");
    }
    offsets
}

fn read_steps<'a>(
    parameters: &mut Parameters<'a>,
    steps: &[StepRef<'a>],
    unstated: &mut bool,
) -> Result<Vec<Step>, CodecError> {
    let mut read = Vec::new();
    for step in steps {
        match step {
            StepRef::Operation(object) => read.push(Step::Operation(operation_id(object)?)),
            StepRef::Function(object) => {
                let mut fields = Fields::new(parameters, object);
                if let Some(function) = function(&mut fields) {
                    read.push(Step::Function(function));
                }
                *unstated |= fields.unstated;
            }
            StepRef::Folder(name, members) => read.push(Step::Folder {
                name: Some(name.clone()),
                steps: read_steps(parameters, members, unstated)?,
            }),
        }
    }
    Ok(read)
}

/// Reads a function step. The step has no name, so the object's label is a
/// parameter of the setup. Its path is what its function outputs.
fn function(fields: &mut Fields<'_, '_>) -> Option<FunctionStep> {
    let class = fields.parameters.graph.class(fields.object)?;
    let native = |text: &str| NonBlankString::new(text).map(NcFunction::Native);
    let function = match class.name {
        "Stop" => match fields.option("Stop") {
            Some("Optional") => Some(NcFunction::OptionalStop),
            Some("Mandatory") => Some(NcFunction::Stop),
            Some(other) => native(other),
            None => native(class.name),
        },
        "Comment" => Some(NcFunction::Message(
            fields.text("Comment").unwrap_or_default().to_owned(),
        )),
        _ => match fields.option("Fixture") {
            Some(code) => work_offset(code)
                .map(NcFunction::WorkOffset)
                .or_else(|| native(code)),
            None => native(class.name),
        },
    };
    let suppressed = suppressed(fields);
    if matches!(function, Some(NcFunction::Native(_))) {
        fields.charge("the function is none that the reader reads");
    } else {
        fields.take(class.name);
    }
    fields.held(&["Label"]);
    fields.rest();
    Some(FunctionStep {
        function: function?,
        suppressed,
        native_ref: native_record_id(fields.object.id().clone()),
    })
}

/// The negation of `Active`.
fn suppressed(fields: &mut Fields<'_, '_>) -> Option<ProcessDimension<bool>> {
    fields.boolean("Active").map(|active| match active {
        Dimension::Literal(active) => Dimension::Literal(!active),
        Dimension::Parameter(active) => Dimension::Negated(active),
        Dimension::Negated(inactive) => Dimension::Parameter(inactive),
    })
}

/// A loss that no record's fields charge.
fn give(parameters: &mut Parameters<'_>, object: &ObjectRecord, detail: &str) {
    let label = parameters.graph.label(object);
    let note = FreecadLossCode::ProcessOperandNotTransferred
        .note(format!("FCStd CAM object {label}: {detail}"));
    parameters.losses.push(note);
}

fn chosen<T>(value: T) -> Choice<T> {
    Choice {
        value: Some(value),
        parameters: BTreeSet::new(),
    }
}

fn native_name(value: &str) -> Result<NativeName, CodecError> {
    Ok(NativeName {
        codec: codec_id!("fcstd"),
        value: NativeNameValue::Text(
            NonBlankString::new(value)
                .ok_or_else(|| CodecError::malformed("empty process text"))?,
        ),
    })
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
mod tests;
