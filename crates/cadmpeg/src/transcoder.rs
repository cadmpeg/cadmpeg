// SPDX-License-Identifier: Apache-2.0
//! Typed prepare/write conversion workflow.

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result as AnyResult};
use cadmpeg_core::decode::{DecodeDemand, NativeDemand, ResourceLimits};
use cadmpeg_ir::codec::write::{
    target::TargetRequest, CadirEncoder, EditSupport, EncodeError, EncodeInput, Encoder,
    ExportPlan, MissingStateForm, OutputNames, Outputs,
};
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::report::{
    check::ValidationReport, decode::DecodeReport, export::ExportReport, strictness::Strictness,
    Severity,
};
use clap::ValueEnum;

use cadmpeg_registry::{ForcedInput, Format, InputCatalog};

use crate::application::artifact_store::{
    self, FileDestination, PayloadSpool, ReportDestination, SidecarPersistOutcome,
};
use crate::application::document::{DocumentEdit, LoadOrigin, LoadedDocument};
use crate::application::refusal::{ApplicationError, ConversionRefusal, RefusalStage};
use crate::application::validators::check_loaded;
use crate::loader;

pub(crate) struct SourceRequest<'a> {
    pub(crate) path: &'a Path,
    pub(crate) forced: Option<ForcedInput>,
    pub(crate) options: DecodeOptions,
    pub(crate) work: cadmpeg_measure::WorkProfile,
    pub(crate) geometry: cadmpeg_registry::GeometryFindings,
}

pub(crate) struct ExportTarget {
    encoder: Box<dyn Encoder>,
    selection: TargetSelection,
}

impl ExportTarget {
    #[must_use]
    pub(crate) fn demand(&self) -> DecodeDemand {
        let demand = self.encoder.demand();
        match demand.native() {
            NativeDemand::All if self.selection.format != Format::Cadir => {
                demand.with_native(NativeDemand::Format(self.encoder.id().static_codec_id()))
            }
            _ => demand,
        }
    }

    pub(crate) fn admit_edit(&self, edit: &DocumentEdit) -> Result<(), ApplicationError> {
        let format = self.selection.format.name();
        match (self.encoder.edit_support(), edit) {
            (EditSupport::VerifiedHistory, _)
            | (
                EditSupport::EvaluatedOnly,
                DocumentEdit::Configuration(_) | DocumentEdit::Recorded,
            ) => Ok(()),
            (EditSupport::EvaluatedOnly, DocumentEdit::Parameters(_)) => {
                Err(ConversionRefusal::EditRequiresHistory {
                    message: format!(
                        "{format} writes evaluated geometry only and cannot keep {}; write a \
                         target whose edit_support is verified_history (`cadmpeg formats --json`)",
                        edit.describe()
                    ),
                }
                .into())
            }
            (EditSupport::UnverifiedHistory, _) => Err(ConversionRefusal::EditTargetUnverified {
                message: format!(
                    "{format} output is not verified to rebuild {} when it reopens without \
                     caches; write a target whose edit_support is verified_history \
                     (`cadmpeg formats --json`)",
                    edit.describe()
                ),
            }
            .into()),
        }
    }

    /// Refuses a target that holds no rigid bodies: a write of the added
    /// records there drops them, and the unedited source with them.
    pub(crate) fn admit_simulation(&self) -> Result<(), ApplicationError> {
        if self.encoder.holds_physics() {
            return Ok(());
        }
        Err(ConversionRefusal::UnsupportedOutputFormat {
            message: format!(
                "--simulation: {} holds no rigid bodies; write usd or cadir",
                self.selection.format.name()
            ),
        }
        .into())
    }
}

const EDIT_WRITE_CODES: [&str; 3] = [
    "export:edit.dropped",
    "export:evaluation.stale",
    "export:edit.unverified",
];

#[derive(Debug, Clone)]
pub(crate) struct TargetSelection {
    format: Format,
    request: Option<String>,
}

impl TargetSelection {
    #[must_use]
    fn new(format: Format, request: Option<String>) -> Self {
        Self { format, request }
    }

    pub(crate) fn resolve(to: Option<&str>, out: Option<&Path>) -> Result<Self, ApplicationError> {
        let inferred = format_from_path(out);
        let extension_dialect = inferred
            .zip(extension(out))
            .and_then(|(format, extension)| format.dialect_for_extension(extension))
            .map(|id| id.as_str().to_owned());
        Ok(match to {
            None => Self::new(
                inferred.ok_or_else(|| uninferred_format(out))?,
                extension_dialect,
            ),
            Some(value) => Self::resolve_value(value, inferred, extension_dialect)?,
        })
    }

    fn resolve_value(
        value: &str,
        inferred: Option<Format>,
        extension_dialect: Option<String>,
    ) -> Result<Self, ApplicationError> {
        if let Some((left, right)) = value.split_once(':') {
            let format = Format::from_name(left)?.ok_or_else(|| {
                ConversionRefusal::UnsupportedOutputFormat {
                    message: format!(
                        "--to {value}: {left} is not an output format of this build; available: {}",
                        Format::vocabulary()
                    ),
                }
            })?;
            if right.is_empty() {
                return Err(anyhow!(
                    "--to {value}: nothing after the colon; write --to {left} for the format alone"
                )
                .into());
            }
            warn_on_extension_disagreement(format, inferred);
            return Ok(Self::new(format, Some(right.to_owned())));
        }
        if let Some(format) = Format::from_name(value)? {
            warn_on_extension_disagreement(format, inferred);
            let dialect = extension_dialect.filter(|_| inferred == Some(format));
            return Ok(Self::new(format, dialect));
        }
        if Format::is_known_name(value)? {
            return Err(ConversionRefusal::UnsupportedOutputFormat {
                message: format!(
                    "--to {value}: {value} is not an output format of this build; available: {}",
                    Format::vocabulary()
                ),
            }
            .into());
        }
        let format = inferred.ok_or_else(|| {
            anyhow!(
                "--to {value}: not an output format of this build ({}), and no output path to read a format from; write --to FORMAT:{value}",
                Format::vocabulary()
            )
        })?;
        Ok(Self::new(format, Some(value.to_owned())))
    }

    fn request(&self) -> TargetRequest<'_> {
        match self.request.as_deref() {
            Some(id) => TargetRequest::Explicit(id),
            None => TargetRequest::Unnamed,
        }
    }
}

fn extension(path: Option<&Path>) -> Option<&str> {
    path.and_then(Path::extension)
        .and_then(|extension| extension.to_str())
}

fn uninferred_format(out: Option<&Path>) -> anyhow::Error {
    let Some((extension, format)) = extension(out)
        .and_then(|extension| Some((extension, Format::read_only_extension(extension)?)))
    else {
        return anyhow!("cannot infer format from the output path; pass --to FORMAT");
    };
    anyhow!(
        "cannot infer format from the output path: this build reads .{extension} as {} and \
         writes {} only as .{}; name the output with that extension, or pass --to {}",
        format.name().as_str(),
        format.name().as_str(),
        format.output_extensions().join(", ."),
        format.name().as_str()
    )
}

fn format_from_path(path: Option<&Path>) -> Option<Format> {
    extension(path).and_then(Format::from_extension)
}

fn warn_on_extension_disagreement(named: Format, inferred: Option<Format>) {
    if let Some(inferred) = inferred.filter(|inferred| *inferred != named) {
        eprintln!(
            "warning: explicit format {} disagrees with output extension format {}; using {}",
            named.name(),
            inferred.name(),
            named.name()
        );
    }
}

/// The reports `--reject-lossy` judges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum LossyScope {
    /// This invocation's decode, or the CADIR parse.
    Decode,
    /// The write.
    Export,
    /// The decode and the write.
    Any,
}

/// The severity floor `--reject-lossy` sets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum LossyFloor {
    /// Every entry.
    #[default]
    Info,
    /// Warnings and above.
    Warning,
    /// Errors and above.
    Error,
    /// Blocking entries.
    Blocking,
}

impl From<LossyFloor> for Severity {
    fn from(floor: LossyFloor) -> Self {
        match floor {
            LossyFloor::Info => Self::Info,
            LossyFloor::Warning => Self::Warning,
            LossyFloor::Error => Self::Error,
            LossyFloor::Blocking => Self::Blocking,
        }
    }
}

/// The strictness flags of `convert`. Each sets a field of the decode's or
/// the write's [`Strictness`] (CADIR v11 §3.5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StrictnessFlags {
    pub(crate) reject_errors: bool,
    pub(crate) reject_empty: bool,
    pub(crate) reject_lossy: Option<LossyScope>,
    pub(crate) lossy_floor: LossyFloor,
    pub(crate) no_salvage: bool,
}

impl StrictnessFlags {
    #[must_use]
    pub(crate) fn decode(self) -> Strictness {
        Strictness {
            floor: matches!(
                self.reject_lossy,
                Some(LossyScope::Decode | LossyScope::Any)
            )
            .then(|| self.lossy_floor.into()),
            ..Strictness::new(self.no_salvage)
        }
    }

    #[must_use]
    pub(crate) fn write(self) -> Strictness {
        let mut strictness = Strictness {
            floor: matches!(
                self.reject_lossy,
                Some(LossyScope::Export | LossyScope::Any)
            )
            .then(|| self.lossy_floor.into()),
            ..Strictness::new(false)
        };
        if self.reject_errors {
            strictness = strictness.with_code("export:record.invalid");
        }
        if self.reject_empty {
            strictness = strictness.with_code("export:output.empty");
        }
        strictness
    }

    #[must_use]
    pub(crate) const fn needs_full_decode(self) -> bool {
        self.reject_lossy.is_some() || self.reject_errors
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DestinationPolicy {
    Stdout { allow_binary: bool },
    File(FileDestination),
}

#[derive(Debug)]
pub(crate) struct ConversionDestinations {
    pub(crate) destination: DestinationPolicy,
    pub(crate) report: Option<ReportDestination>,
}

impl clap::Args for ConversionDestinations {
    fn augment_args(command: clap::Command) -> clap::Command {
        artifact_store::OutputDestinations::augment_args(command).arg(
            artifact_store::bool_flag(
                "binary_stdout",
                "binary-stdout",
                "Stream a binary output format to standard output anyway",
            )
            .hide(true),
        )
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        Self::augment_args(command)
    }
}

impl clap::FromArgMatches for ConversionDestinations {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let outputs = artifact_store::OutputDestinations::from_arg_matches(matches)?;
        Ok(Self {
            destination: match outputs.output.0 {
                Some(file) => DestinationPolicy::File(file),
                None => DestinationPolicy::Stdout {
                    allow_binary: matches.get_flag("binary_stdout"),
                },
            },
            report: outputs.report,
        })
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl DestinationPolicy {
    #[must_use]
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::Stdout { .. } => None,
            Self::File(destination) => Some(&destination.path),
        }
    }

    fn admit_target(&self, target: &ExportTarget) -> Result<(), ApplicationError> {
        if !matches!(
            self,
            Self::Stdout {
                allow_binary: false
            }
        ) {
            return Ok(());
        }
        let format = target.selection.format;
        let (binary, dialect) = match target.selection.request() {
            TargetRequest::Explicit(name) => target.encoder.targets().find(name).map_or_else(
                || (format.is_binary(), None),
                |(_, entry)| (format.is_binary_dialect(&entry.id), Some(&entry.id)),
            ),
            TargetRequest::Unnamed | TargetRequest::Inherit => (format.is_binary(), None),
        };
        if binary {
            return Err(binary_stdout_refusal(format, dialect));
        }
        Ok(())
    }

    pub(crate) fn resolve(&self, source: &Path) -> AnyResult<ResolvedDestination> {
        match self {
            Self::Stdout { .. } => Ok(ResolvedDestination::Stdout),
            Self::File(destination) => {
                destination.check(source)?;
                Ok(ResolvedDestination::File(destination.path.clone()))
            }
        }
    }
}

/// The request to add the physical records that a simulation needs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Simulation {
    /// The density of a body that states none.
    pub(crate) density: Option<cadmpeg_measure::Density>,
}

#[derive(Debug, Clone)]
pub(crate) struct ConversionPolicy {
    pub(crate) strictness: StrictnessFlags,
    pub(crate) missing_states: MissingStateForm,
    pub(crate) simulation: Option<Simulation>,
    pub(crate) destination: DestinationPolicy,
    pub(crate) dry_run: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum ResolvedDestination {
    Stdout,
    File(PathBuf),
}

impl ResolvedDestination {
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::Stdout => None,
            Self::File(path) => Some(path),
        }
    }
}

pub(crate) struct PreparedConversion<'a> {
    pub(crate) document: LoadedDocument,
    inputs: &'a InputCatalog,
    source: &'a SourceRequest<'a>,
    /// Whether the export refuses a document whose check did not run to its
    /// end.
    requires_check: bool,
    encoder: Box<dyn Encoder>,
    selection: TargetSelection,
    assets: loader::companions::Directory,
    destination: ResolvedDestination,
    allow_binary_stdout: bool,
    spool: Option<PayloadSpool>,
    write_strictness: Strictness,
    missing_states: MissingStateForm,
}

#[derive(Debug, Clone)]
pub(crate) enum Validation {
    Complete(ValidationReport),
    Incomplete(String),
}

impl Validation {
    #[must_use]
    pub(crate) const fn report(&self) -> Option<&ValidationReport> {
        match self {
            Self::Complete(report) => Some(report),
            Self::Incomplete(_) => None,
        }
    }

    fn into_report(self) -> Option<ValidationReport> {
        match self {
            Self::Complete(report) => Some(report),
            Self::Incomplete(_) => None,
        }
    }
}

pub(crate) struct OpenedConversion {
    pub(crate) document: LoadedDocument,
    pub(crate) spool: Option<PayloadSpool>,
    destination: ResolvedDestination,
    assets: loader::companions::Directory,
}

impl OpenedConversion {
    pub(crate) fn emit_cadir(
        mut self,
        limits: ResourceLimits,
    ) -> Result<(LoadedDocument, ExportEmission), ApplicationError> {
        let rendering = self.document.take_rendering();
        let input = self.document.encode_input().with_limits(limits);
        let plan_error = |error| {
            ApplicationError::from(error)
                .at_stage(RefusalStage::Plan)
                .with_load(&self.document)
        };
        let emitted = if matches!(self.destination, ResolvedDestination::Stdout) {
            let plan = CadirEncoder
                .plan_stream(input.with_bounds_clean(self.document.bounds_clean))
                .map_err(plan_error)?;
            emit_cadir_stdout(plan, &self.document.origin)
        } else {
            let mut input = input.with_borrowed_annotations();
            if let Some(spool) = &self.spool {
                input = input.with_spool(spool);
            }
            let plan = match rendering {
                Some(rendering) => CadirEncoder.plan_rendered(input, rendering),
                None => CadirEncoder.plan(input),
            }
            .map_err(plan_error)?;
            emit_export_plan(
                plan,
                Format::Cadir,
                &self.destination,
                &self.document.origin,
            )
        };
        let emission = emitted
            .map_err(|error| ApplicationError::from(error).at_stage(RefusalStage::Export))?;
        Ok((self.document, emission))
    }
}

pub(crate) fn open_conversion(
    inputs: &InputCatalog,
    source: &SourceRequest<'_>,
    target: &ExportTarget,
    policy: &ConversionPolicy,
) -> Result<OpenedConversion, ApplicationError> {
    let format = target.selection.format;
    policy.destination.admit_target(target)?;
    let destination = policy
        .destination
        .resolve(source.path)
        .map_err(ApplicationError::from)?;

    let spool = match &destination {
        ResolvedDestination::File(path)
            if target.encoder.uses_spool(target.selection.request()) && !policy.dry_run =>
        {
            PayloadSpool::beside(path)
        }
        ResolvedDestination::File(_) | ResolvedDestination::Stdout => None,
    };
    let readers = if format == Format::Cadir && matches!(destination, ResolvedDestination::File(_))
    {
        loader::DigestReaders::Any
    } else if target.encoder.compares_unedited() {
        loader::DigestReaders::Writer(target.encoder.id())
    } else {
        loader::DigestReaders::None
    };
    let document = loader::load_artifact_spooled(
        inputs,
        source.path,
        &source.options,
        source.forced,
        if format == Format::Cadir {
            spool.as_ref()
        } else {
            None
        },
        readers,
    )?;
    Ok(OpenedConversion {
        document,
        spool,
        destination,
        assets: loader::companions::Directory::beside(source.path),
    })
}

pub(crate) fn prepare_opened<'a>(
    opened: OpenedConversion,
    inputs: &'a InputCatalog,
    source: &'a SourceRequest<'a>,
    target: ExportTarget,
    policy: &ConversionPolicy,
) -> Result<PreparedConversion<'a>, ApplicationError> {
    let OpenedConversion {
        mut document,
        spool,
        destination,
        assets,
    } = opened;
    let edit = document
        .edit_since_decode(&source.options.policy)
        .map_err(|error| ApplicationError::from(anyhow::Error::new(error)).with_load(&document))?;
    if let Some(edit) = &edit {
        target
            .admit_edit(edit)
            .map_err(|error| error.with_load(&document))?;
    }
    if let Some(faceted) = faceted(&document, target.selection.format, source)
        .map_err(|error| ApplicationError::from(error).with_load(&document))?
    {
        for loss in &faceted.losses {
            eprintln!(
                "warning: {}: {}",
                cadmpeg_ir::report::strictness::code_name(&loss.code),
                loss.message
            );
        }
        document.ir = faceted.ir;
        if let LoadOrigin::Decoded { report, .. } = &mut document.origin {
            report.losses.extend(faceted.losses);
        }
    }
    let mut write_strictness = policy.strictness.write();
    if let Some(simulation) = policy.simulation {
        add_simulation(&mut document, simulation, &source.options.policy)
            .map_err(|error| error.with_load(&document))?;
        let losses = document.load_reports().simulation.unwrap_or_default();
        if let Some(entry) = write_strictness.first_refused(losses, false) {
            let refusal = ConversionRefusal::StrictMeasureRejected {
                decode_report: document.reported_decode().cloned(),
                operation: "simulation",
                loss: Box::new(losses[entry].clone()),
            };
            return Err(ApplicationError::from(refusal).with_load(&document));
        }
    }
    if edit.is_some() {
        for code in EDIT_WRITE_CODES {
            write_strictness = write_strictness.with_code(code);
        }
    }
    Ok(PreparedConversion {
        document,
        inputs,
        source,
        requires_check: policy.strictness.reject_errors,
        encoder: target.encoder,
        selection: target.selection,
        assets,
        destination,
        allow_binary_stdout: matches!(
            policy.destination,
            DestinationPolicy::Stdout { allow_binary: true }
        ),
        spool,
        write_strictness,
        missing_states: policy.missing_states,
    })
}

/// The faceted form of a document of meshes for a target of exact faces.
fn faceted(
    document: &LoadedDocument,
    target: Format,
    source: &SourceRequest<'_>,
) -> Result<Option<cadmpeg_registry::Faceted>, cadmpeg_core::CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let ctx = cadmpeg_core::decode::DecodeContext::for_loaded_input_with_demand(
        &arena,
        &source.options.policy,
        document.input_bytes,
        source.options.demand,
    )?;
    let faceted = cadmpeg_registry::faceted_for(&ctx, &document.ir, target)?;
    ctx.finish_session()?;
    Ok(faceted)
}

fn add_simulation(
    document: &mut LoadedDocument,
    simulation: Simulation,
    policy: &cadmpeg_core::decode::DecodePolicy,
) -> Result<(), ApplicationError> {
    let measure = |error| ApplicationError::from(error).at_stage(RefusalStage::Measure);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let ctx =
        cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, policy, document.input_bytes)
            .map_err(measure)?;
    let added = document.add_simulation(&ctx, simulation.density);
    let finished = ctx.finish_session();
    added.map_err(|error| match error {
        cadmpeg_mechanism::MechanismError::Measure(cadmpeg_measure::MeasureError::Codec(error)) => {
            measure(error)
        }
        error => ApplicationError::from(anyhow::Error::new(error)),
    })?;
    finished.map_err(measure)
}

fn binary_stdout_refusal(
    format: Format,
    dialect: Option<&cadmpeg_core::dialect::DialectId>,
) -> ApplicationError {
    let name = format.name();
    let label = match dialect {
        Some(dialect) => dialect.as_str(),
        None => name.as_str(),
    };
    ConversionRefusal::BinaryStdoutRejected {
        message: format!(
            "refusing to write binary {label} to standard output; pass -o FILE.{name}, or \
             --input-format {name} (alias --from) if you meant to force how the INPUT is \
             read; pass --binary-stdout to stream the bytes anyway"
        ),
    }
    .into()
}

fn one_stdout_refusal(format: Format, files: usize) -> ApplicationError {
    ApplicationError::from(anyhow!(
        "the {} encode writes {files} files, and standard output takes one; name an output file",
        format.name()
    ))
    .at_stage(RefusalStage::Plan)
}

fn is_resource_limit(error: &ApplicationError) -> bool {
    matches!(
        error.refusal(),
        Some(ConversionRefusal::ResourceLimit { .. })
    )
}

impl<'a> PreparedConversion<'a> {
    /// Checks the document and plans its export. A check that a resource limit
    /// ends leaves the export with a plain document, unless
    /// [`Self::requires_check`].
    pub(crate) fn plan(mut self) -> Result<PlannedConversion<'a>, ApplicationError> {
        let rendering = self.document.take_rendering();
        let options = &self.source.options;
        let checked = match check_loaded(
            self.inputs,
            &self.document,
            &options.policy,
            self.source.work,
            self.source.geometry,
            options.demand,
        ) {
            Ok(checked) => Ok(checked),
            Err(error) if !self.requires_check && is_resource_limit(&error) => {
                Err(error.to_string())
            }
            Err(error) => return Err(error.with_load(&self.document)),
        };
        let names = self.output_names()?;
        let document = match &checked {
            Ok(checked) => EncodeInput::checked(checked),
            Err(_) => self.document.encode_input(),
        };
        let mut input = document
            .with_assets(&self.assets)
            .with_target(self.selection.request())
            .with_limits(options.policy.limits)
            .with_missing_states(self.missing_states)
            .with_strictness(&self.write_strictness);
        if let Some(names) = &names {
            input = input.with_outputs(Outputs::Named(names));
        }
        let path = self.destination.path();
        let stem = path.and_then(|path| Some(path.file_stem()?.to_string_lossy()));
        if let Some(stem) = &stem {
            input = input.with_stem(stem);
        }
        if let Some(spool) = &self.spool {
            input = input.with_spool(spool);
        }
        let planned = match rendering {
            Some(rendering) if self.selection.format == Format::Cadir => {
                CadirEncoder.plan_rendered(input, rendering)
            }
            Some(_) | None => self.encoder.plan(input),
        };
        let validation = match checked {
            Ok(checked) => Validation::Complete(checked.into_report()),
            Err(reason) => Validation::Incomplete(reason),
        };
        let plan = match planned {
            Ok(plan) => plan,
            Err(error) => {
                return Err(plan_refusal(
                    error,
                    self.document.reported_decode().cloned(),
                    validation.into_report(),
                )
                .with_load(&self.document));
            }
        };
        let stdout = matches!(self.destination, ResolvedDestination::Stdout);
        if stdout && plan.outputs().len() > 1 {
            return Err(one_stdout_refusal(
                self.selection.format,
                plan.outputs().len(),
            ));
        }
        if stdout && !self.allow_binary_stdout {
            if let Some(dialect) = plan
                .report()
                .target()
                .filter(|dialect| self.selection.format.is_binary_dialect(dialect))
            {
                return Err(binary_stdout_refusal(self.selection.format, Some(dialect)));
            }
        }
        Ok(PlannedConversion {
            plan,
            prepared: self,
            validation,
        })
    }

    fn output_names(&self) -> Result<Option<OutputNames>, ApplicationError> {
        let definitions = self.encoder.output_definitions(&self.document.ir);
        if definitions.len() < 2 {
            return Ok(None);
        }
        let path = match &self.destination {
            ResolvedDestination::Stdout => {
                return Err(one_stdout_refusal(self.selection.format, definitions.len()));
            }
            ResolvedDestination::File(path) => path,
        };
        let text =
            |part: Option<&std::ffi::OsStr>| part.map(|part| part.to_string_lossy().into_owned());
        let file_name = text(path.file_name()).unwrap_or_default();
        let stem = text(path.file_stem()).unwrap_or_default();
        let extension = text(path.extension());
        let mut names = OutputNames::new();
        for (position, definition) in definitions.into_iter().enumerate() {
            let Some(definition) = definition else {
                continue;
            };
            let name = match (position, &extension) {
                (0, _) => file_name.clone(),
                (_, Some(extension)) => format!("{stem}-{position}.{extension}"),
                (_, None) => format!("{stem}-{position}"),
            };
            if let Some(name) = cadmpeg_core::text::NonBlankString::new(name) {
                names.insert(definition, name);
            }
        }
        Ok(Some(names))
    }

    pub(crate) const fn format(&self) -> Format {
        self.selection.format
    }
}

pub(crate) struct PlannedConversion<'a> {
    plan: ExportPlan,
    prepared: PreparedConversion<'a>,
    validation: Validation,
}

impl<'a> PlannedConversion<'a> {
    pub(crate) fn carried_errors(&self) -> usize {
        self.plan.carried_errors().len()
    }

    /// What the check of the planned document gave.
    #[must_use]
    pub(crate) const fn validation(&self) -> &Validation {
        &self.validation
    }

    #[must_use]
    pub(crate) const fn prepared(&self) -> &PreparedConversion<'a> {
        &self.prepared
    }

    #[must_use]
    pub(crate) fn report(&self) -> &ExportReport {
        self.plan.report()
    }

    pub(crate) fn output_paths(&self) -> Vec<PathBuf> {
        self.prepared.destination.path().map_or(Vec::new(), |path| {
            artifact_store::output_paths(path, self.plan.outputs())
        })
    }

    pub(crate) fn sidecar_path(&self) -> Option<PathBuf> {
        let ResolvedDestination::File(path) = &self.prepared.destination else {
            return None;
        };
        if self.prepared.selection.format == Format::Cadir
            && self.prepared.document.origin.fidelity().is_some()
        {
            cadmpeg_ir::decode_sidecar_path(path)
        } else {
            None
        }
    }

    pub(crate) fn write(self) -> AnyResult<ExportEmission> {
        emit_export_plan(
            self.plan,
            self.prepared.selection.format,
            &self.prepared.destination,
            &self.prepared.document.origin,
        )
    }
}

pub(crate) struct ExportEmission {
    pub(crate) report: ExportReport,
    pub(crate) artifact: EmittedArtifact,
}

pub(crate) enum EmittedArtifact {
    File {
        written: Vec<artifact_store::WrittenFile>,
        sidecar: SidecarPersistOutcome,
    },
    Stdout,
    StdoutWithoutSidecar,
}

fn plan_refusal(
    error: EncodeError,
    decode_report: Option<DecodeReport>,
    validation: Option<ValidationReport>,
) -> ApplicationError {
    match error {
        EncodeError::UnsupportedTarget(refusal) => ConversionRefusal::UnsupportedTarget {
            refusal,
            decode_report,
            validation,
        }
        .into(),
        EncodeError::StrictRejected(rejection) => ConversionRefusal::StrictExportRejected {
            decode_report,
            validation,
            rejection: Box::new(rejection),
        }
        .into(),
        EncodeError::Failed(failure) => ConversionRefusal::EncodeFailed {
            failure,
            edited_features: None,
            decode_report,
            validation,
        }
        .into(),
        error => ApplicationError::from(error).at_stage(RefusalStage::Plan),
    }
}

const STDOUT_BUFFER_BYTES: usize = 2 * 1024 * 1024;

pub(crate) fn emit_cadir_stdout(
    plan: cadmpeg_ir::codec::write::CadirStreamPlan<'_>,
    origin: &LoadOrigin,
) -> AnyResult<ExportEmission> {
    let needs_sidecar = origin.fidelity().is_some();
    let stdout = io::stdout().lock();
    let mut writer = BufWriter::with_capacity(STDOUT_BUFFER_BYTES, stdout);
    let report = plan.write_to(&mut writer)?;
    writer.flush()?;
    Ok(ExportEmission {
        report,
        artifact: if needs_sidecar {
            EmittedArtifact::StdoutWithoutSidecar
        } else {
            EmittedArtifact::Stdout
        },
    })
}

pub(crate) fn emit_export_plan(
    mut plan: ExportPlan,
    format: Format,
    destination: &ResolvedDestination,
    origin: &LoadOrigin,
) -> AnyResult<ExportEmission> {
    let needs_sidecar = format == Format::Cadir && origin.fidelity().is_some();
    match destination {
        ResolvedDestination::File(path) => {
            let annotations_unchanged = plan.annotations_unchanged();
            let annotations = plan.take_annotations();
            let sidecar_annotations = annotations.as_ref().or_else(|| {
                annotations_unchanged
                    .then(|| origin.fidelity().map(|fidelity| &fidelity.annotations))
                    .flatten()
            });
            let (report, written) = artifact_store::write_plan_atomic(path, plan)?;
            let sidecar = match written.iter().find(|file| &file.path == path) {
                Some(file) if format == Format::Cadir => artifact_store::persist_decode_sidecar(
                    path,
                    &file.sha256,
                    origin,
                    sidecar_annotations,
                )?,
                Some(_) | None => SidecarPersistOutcome::Absent,
            };
            Ok(ExportEmission {
                report,
                artifact: EmittedArtifact::File { written, sidecar },
            })
        }
        ResolvedDestination::Stdout => {
            let stdout = io::stdout().lock();
            let mut writer = BufWriter::with_capacity(STDOUT_BUFFER_BYTES, stdout);
            let report = plan.write_to(&mut writer)?;
            writer.flush()?;
            Ok(ExportEmission {
                report,
                artifact: if needs_sidecar {
                    EmittedArtifact::StdoutWithoutSidecar
                } else {
                    EmittedArtifact::Stdout
                },
            })
        }
    }
}

/// Builds an [`ExportTarget`] from the command-line selection.
///
/// This constructs the selected encoder without interpreting its dialect
/// token. The encoder's sealed `plan` resolves catalog membership,
/// source-dependent inheritance, and input-conditioned delivery once.
///
/// The strictness flags are a policy, never a target: reading one as a target
/// would turn `convert a.step -o b.step --reject-lossy=export` into an
/// explicit AP214 request, silently rewriting the schema of a file the caller
/// only asked to check for losses.
pub(crate) fn export_target(selection: TargetSelection) -> ExportTarget {
    let encoder = cadmpeg_registry::build_encoder(selection.format);
    ExportTarget { encoder, selection }
}

#[cfg(test)]
mod tests;
