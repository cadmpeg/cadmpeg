// SPDX-License-Identifier: Apache-2.0
//! The `cadmpeg` command-line interface.
//!
//! Convert native CAD files between formats, inspect their contents, and
//! compare two files. See the package README for workflows, format limits,
//! loss reporting, and exit-status semantics.

mod application;
mod commands;
mod design_diff;
mod design_projection;
mod digits;
mod edit;
mod input_format;
mod inspect;
#[cfg(test)]
mod integration_tests;
mod loader;
mod measure;
mod query;
mod registry_view;
mod reject_json;
mod repro;
#[cfg(feature = "sldprt")]
mod scrub;
mod selection;
mod standard_input;
#[cfg(test)]
mod test_support;

use std::path::PathBuf;
use std::process::ExitCode;

use cadmpeg_registry::{ForcedInput, InputCatalog};
use clap::{Args, Parser, Subcommand, ValueEnum};
use registry_view::{print_dialects, print_formats};

use crate::application::artifact_store::{OutputDestinations, ReportFile};
use crate::application::transcoder::{
    ConversionDestinations, DestinationPolicy, LossyFloor, LossyScope, StrictnessFlags,
};

/// glibc's allocator serves worker threads from arenas apart from the main
/// thread's, reuses memory freed in an arena only for allocations in that
/// arena, and returns it to the system only from the arena's top. A command
/// whose decode, tessellation or checks run on worker threads keeps that
/// memory resident after the workers finish. jemalloc returns pages freed in
/// any of its arenas to the system within seconds.
///
/// jemalloc fixes its page size when it is built and refuses to start under
/// a larger one, and some aarch64 Linux kernels use 16 or 64 KiB pages, so
/// only x86-64, whose pages are 4 KiB, uses it.
#[cfg(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[derive(Debug, Parser)]
#[command(
    name = "cadmpeg",
    version,
    about = "Convert, edit, check, and query native CAD files and their design history.",
    long_about = "Convert, edit, check, and query native CAD files and their design history.\n\n\
                  Reads vendor CAD files into neutral CADIR, writes them in another format, \
                  edits parameters and configurations, and prints tables of the decoded design.",
    after_help = "Examples:\n  \
                  cadmpeg convert part.sldprt -o part.step\n  \
                  cadmpeg edit part.cadir.json --set width=30mm -o part.edited.cadir.json\n  \
                  cadmpeg check part.sldprt\n  \
                  cadmpeg query features corpus/f3d/timeline_suppressed_rolled.f3d\n  \
                  cadmpeg inspect part.sldprt\n  \
                  cadmpeg diff a.sldprt b.step\n  \
                  cadmpeg measure part.step\n\n\
                  Exit codes: 0 success, 1 negative verdict (failed check, refused write, models differ) or a semantic refusal of the input, 2 operational error."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Clone, Args)]
struct InputArgs {
    #[arg(
        long,
        visible_alias = "from",
        value_parser = crate::input_format::input_format_parser()
    )]
    input_format: Option<ForcedInput>,
}

#[derive(Debug, Clone, Copy, Args)]
struct ListingArgs {
    #[arg(short, long)]
    verbose: bool,
}

#[derive(Debug, Clone, Args)]
struct DecodeArgs {
    #[arg(long)]
    container_only: bool,
    #[command(flatten)]
    policy: DecodePolicyArgs,
}

#[derive(Debug, Clone, Args)]
struct DecodePolicyArgs {
    #[arg(long)]
    no_salvage: bool,
    #[arg(long, value_enum, default_value_t = LimitProfile::Desktop)]
    limits: LimitProfile,
    #[arg(long)]
    max_input_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum MissingStates {
    GeometryTrue,
    HistoryTrue,
}

impl From<MissingStates> for cadmpeg_ir::codec::write::MissingStateForm {
    fn from(form: MissingStates) -> Self {
        match form {
            MissingStates::GeometryTrue => Self::GeometryTrue,
            MissingStates::HistoryTrue => Self::HistoryTrue,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum LimitProfile {
    Desktop,
    Service,
}

impl DecodeArgs {
    fn options(&self) -> cadmpeg_ir::DecodeOptions {
        self.options_for(cadmpeg_core::decode::DecodeDemand::everything())
    }

    fn options_for(&self, demand: cadmpeg_core::decode::DecodeDemand) -> cadmpeg_ir::DecodeOptions {
        let demand = if self.container_only {
            cadmpeg_core::decode::DecodeDemand::at(cadmpeg_core::decode::DecodeDepth::Container)
        } else {
            demand
        };
        self.policy.options_for(demand)
    }
}

impl DecodePolicyArgs {
    fn options_for(&self, demand: cadmpeg_core::decode::DecodeDemand) -> cadmpeg_ir::DecodeOptions {
        cadmpeg_ir::DecodeOptions {
            demand,
            policy: cadmpeg_core::decode::DecodePolicy {
                limits: self.limits.limits(self.max_input_bytes),
            },
            strictness: cadmpeg_ir::report::strictness::Strictness {
                pinned: self.no_salvage,
                ..Default::default()
            },
        }
    }
}

impl LimitProfile {
    const fn work_profile(self) -> cadmpeg_measure::WorkProfile {
        match self {
            LimitProfile::Desktop => cadmpeg_measure::WorkProfile::Desktop,
            LimitProfile::Service => cadmpeg_measure::WorkProfile::Service,
        }
    }

    const fn limits(self, max_input_bytes: Option<u64>) -> cadmpeg_core::decode::ResourceLimits {
        let mut limits = match self {
            LimitProfile::Desktop => cadmpeg_core::decode::ResourceLimits::desktop(),
            LimitProfile::Service => cadmpeg_core::decode::ResourceLimits::service(),
        };
        if let Some(max_input_bytes) = max_input_bytes {
            limits.max_input_bytes = max_input_bytes;
        }
        limits
    }
}

#[derive(Debug, Args)]
struct WriteArgs {
    #[arg(short, long, visible_alias = "to", value_name = "FORMAT[:DIALECT]")]
    format: Option<String>,
    #[command(flatten)]
    destinations: ConversionDestinations,
    #[arg(long)]
    dry_run: bool,
    #[command(flatten)]
    refusals: WriteRefusals,
    #[arg(long)]
    geometry_findings: bool,
    #[arg(
        long,
        value_enum,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "any",
        value_name = "SCOPE"
    )]
    reject_lossy: Option<LossyScope>,
    #[arg(
        long,
        value_enum,
        default_value_t = LossyFloor::Info,
        requires = "reject_lossy",
        value_name = "SEVERITY"
    )]
    reject_lossy_floor: LossyFloor,
    #[arg(long, value_enum, default_value_t = MissingStates::GeometryTrue)]
    missing_states: MissingStates,
}

#[derive(Debug, Args)]
struct WriteRefusals {
    #[arg(long)]
    reject_errors: bool,
    #[arg(long)]
    reject_empty: bool,
}

impl WriteArgs {
    fn conversion(
        self,
        full_decode: bool,
        no_salvage: bool,
        forced_input: Option<ForcedInput>,
    ) -> (Option<String>, commands::ConversionArgs) {
        let conversion = commands::ConversionArgs {
            strictness: StrictnessFlags {
                reject_errors: self.refusals.reject_errors,
                reject_empty: self.refusals.reject_empty,
                reject_lossy: self.reject_lossy,
                lossy_floor: self.reject_lossy_floor,
                no_salvage,
            },
            missing_states: self.missing_states.into(),
            full_decode,
            geometry_findings: self.geometry_findings,
            destination: self.destinations.destination,
            report: self.destinations.report,
            forced_input,
            dry_run: self.dry_run,
        };
        (self.format, conversion)
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    #[cfg(feature = "sldprt")]
    Scrub(scrub::ScrubArgs),
    #[command(
        display_order = 1,
        mut_arg("container_only", |arg| arg.help(
            "Read the container only; do not decode geometry. The target holds what the container read gives"
        )),
        after_help = "Examples:\n  cadmpeg convert part.sldprt -o part.step\n  cadmpeg convert part.sldprt -o out.3dm --to rhino:archive-80\n  cadmpeg convert part.f3d -o out.igs --to 5.1\n  cadmpeg convert part.f3d --to step\n  cadmpeg convert part.f3d -o out.step --dry-run --report -"
    )]
    Convert {
        #[command(flatten)]
        file: inspect::FileArg,
        #[command(flatten)]
        _reject_json: crate::reject_json::RejectJson,
        #[command(flatten)]
        write: WriteArgs,
        #[arg(long, conflicts_with = "container_only")]
        full_decode: bool,
        #[command(flatten)]
        input_args: InputArgs,
        #[command(flatten)]
        decode: DecodeArgs,
        #[command(flatten)]
        listing: ListingArgs,
    },
    #[command(
        display_order = 1,
        group(clap::ArgGroup::new("change").args(["set", "config"]).required(true)),
        after_help = "Examples:\n  cadmpeg edit part.cadir.json --set width=30mm -o part.edited.cadir.json --report -\n  cadmpeg edit part.cadir.json --config Machined -o part.edited.cadir.json\n  cadmpeg edit part.cadir.json --set width=30mm -o part.edited.cadir.json --dry-run --report -"
    )]
    Edit {
        #[command(flatten)]
        file: inspect::FileArg,
        #[command(flatten)]
        _reject_json: crate::reject_json::RejectJson,
        #[command(flatten)]
        write: WriteArgs,
        #[arg(
            long,
            value_name = "PARAM=VALUE",
            action = clap::ArgAction::Append,
            conflicts_with = "config"
        )]
        set: Vec<String>,
        #[arg(long, value_name = "ID", conflicts_with = "set")]
        config: Option<String>,
        #[arg(long, value_name = "ID", conflicts_with = "set")]
        scope: Option<String>,
        #[command(flatten)]
        input_args: InputArgs,
        #[command(flatten)]
        decode: DecodePolicyArgs,
        #[command(flatten)]
        listing: ListingArgs,
    },
    #[command(
        display_order = 8,
        after_help = "Examples:\n  cadmpeg formats\n  cadmpeg formats --json"
    )]
    Formats {
        #[arg(long)]
        json: bool,
    },
    #[command(
        display_order = 9,
        after_help = "Examples:\n  cadmpeg dialects\n  cadmpeg dialects rhino\n  cadmpeg dialects --json\n  cadmpeg dialects step --json"
    )]
    Dialects {
        format: Option<String>,
        #[arg(long)]
        json: bool,
    },
    #[command(
        display_order = 2,
        args_conflicts_with_subcommands = true,
        subcommand_negates_reqs = true,
        subcommand_help_heading = "Tools",
        after_help = "Examples:\n  cadmpeg inspect part.sldprt\n  \
                      cadmpeg inspect features corpus/f3d/combine_join_control.f3d\n  \
                      cadmpeg query features corpus/freecad_fcstd/fixtures/design_history.FCStd"
    )]
    Inspect(inspect::InspectArgs),
    #[command(
        display_order = 6,
        after_help = "Examples:\n  cadmpeg dump part.sldprt -o part.cadir.json"
    )]
    Dump {
        #[command(flatten)]
        file: inspect::FileArg,
        #[command(flatten)]
        _reject_json: crate::reject_json::RejectJson,
        #[command(flatten)]
        destinations: OutputDestinations,
        #[command(flatten)]
        input_args: InputArgs,
        #[command(flatten)]
        decode: DecodeArgs,
        #[command(flatten)]
        listing: ListingArgs,
    },
    #[command(
        display_order = 7,
        subcommand_help_heading = "Views",
        after_help = "Examples:\n  cadmpeg query losses report.json\n  cadmpeg query lowering report.json\n  cadmpeg query counts corpus/alibre/box.stp\n  cadmpeg query summary corpus/alibre/box.stp"
    )]
    Query {
        #[command(subcommand)]
        view: query::QueryView,
    },
    #[command(after_help = "Examples:\n  \
            cadmpeg check model.cadir.json --report report.json\n  \
            cadmpeg repro --report report.json --finding 0 -o bundle.json\n  \
            cadmpeg repro --report report.json --finding 0 -o bundle.json --shrink\n  \
            cadmpeg repro --report report.json --finding 0 -o bundle.json --shrink --shrink-budget 30")]
    Repro(repro::ReproArgs),
    #[command(
        display_order = 4,
        after_help = "Examples:\n  cadmpeg check part.sldprt"
    )]
    Check {
        #[arg(long)]
        fragment: bool,
        #[command(flatten)]
        file: inspect::FileArg,
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        report: ReportFile,
        #[command(flatten)]
        input_args: InputArgs,
        #[command(flatten)]
        decode: DecodeArgs,
        #[command(flatten)]
        listing: ListingArgs,
    },
    #[command(
        display_order = 5,
        after_help = "Examples:\n  cadmpeg measure part.step\n  cadmpeg measure part.step --faces --kind cylinder --tsv\n  cadmpeg measure part.step --face face#46 --json\n  cadmpeg measure corpus/f3d/timeline_suppressed_rolled.f3d --evaluation after-260\n  cadmpeg measure corpus/f3d/timeline_suppressed_rolled.f3d --reject-stale\n  cadmpeg measure part.step --mesh --chord 0.01 --angle 0.25\n\n\
                      measure is not a verdict: exit status 0 means the measurement completed,\n\
                      and an unavailable quantity is data. Exit status 1 is a semantic refusal\n\
                      of the input (`strict_measure_rejected`, `stale_state_rejected`).\n\
                      `cadmpeg diff A B --geometry` compares two models."
    )]
    Measure {
        #[command(flatten)]
        file: inspect::FileArg,
        #[command(flatten, next_help_heading = "Selection")]
        selection: measure::SelectionArgs,
        #[command(flatten, next_help_heading = "Design state")]
        history: measure::HistoryArgs,
        #[arg(long, conflicts_with = "tsv", help_heading = "Output")]
        json: bool,
        #[arg(long, help_heading = "Output")]
        tsv: bool,
        #[arg(
            long,
            value_name = "VALUE",
            value_parser = parse_density,
            help_heading = "Measurement"
        )]
        density: Option<cadmpeg_measure::Density>,
        #[arg(long, help_heading = "Mesh")]
        mesh: bool,
        #[arg(
            long,
            requires = "mesh",
            value_name = "FLOAT",
            value_parser = parse_mesh_tolerance,
            help_heading = "Mesh"
        )]
        chord: Option<f64>,
        #[arg(
            long,
            requires = "mesh",
            value_name = "FLOAT",
            value_parser = parse_mesh_tolerance,
            help_heading = "Mesh"
        )]
        angle: Option<f64>,
        #[command(flatten, next_help_heading = "Output")]
        report: ReportFile,
        #[arg(long, help_heading = "Measurement")]
        reject_empty: bool,
        #[command(flatten, next_help_heading = "Input")]
        input_args: InputArgs,
        #[command(flatten, next_help_heading = "Input")]
        decode: DecodePolicyArgs,
        #[command(flatten, next_help_heading = "Output")]
        listing: ListingArgs,
    },
    #[command(
        display_order = 3,
        after_help = "Examples:\n  cadmpeg diff a.sldprt b.step\n  cadmpeg diff before.f3d after.f3d\n  cadmpeg diff part.step part_rt.step --geometry\n\n\
                      Exit status 1 means the models differ. With --geometry or --design\n\
                      it means that comparison does not agree, or it cannot decide.\n\
                      --geometry and --design together agree only when both agree.\n\
                      A refused or exhausted face is named with its reason.\n\
                      `inspect cmp` compares raw bytes, not decoded models."
    )]
    Diff {
        a: PathBuf,
        b: PathBuf,
        #[arg(
            long,
            value_name = "FORMAT",
            value_parser = crate::input_format::input_format_parser()
        )]
        from_a: Option<ForcedInput>,
        #[arg(
            long,
            value_name = "FORMAT",
            value_parser = crate::input_format::input_format_parser()
        )]
        from_b: Option<ForcedInput>,
        #[arg(long)]
        json: bool,
        #[arg(long, conflicts_with = "container_only")]
        geometry: bool,
        #[arg(long, requires = "geometry", value_name = "REL", value_parser = parse_relative_floor)]
        geometry_tolerance: Option<f64>,
        #[arg(long, conflicts_with = "container_only")]
        design: bool,
        #[arg(long, requires = "geometry", conflicts_with_all = ["json", "design"])]
        tsv: bool,
        #[command(flatten)]
        report: ReportFile,
        #[command(flatten)]
        decode: DecodeArgs,
    },
}

impl Command {
    const fn verbose(&self) -> bool {
        match self {
            #[cfg(feature = "sldprt")]
            Self::Scrub(_) => false,
            Self::Convert { listing, .. }
            | Self::Edit { listing, .. }
            | Self::Dump { listing, .. }
            | Self::Check { listing, .. }
            | Self::Measure { listing, .. } => listing.verbose,
            Self::Formats { .. }
            | Self::Dialects { .. }
            | Self::Inspect(_)
            | Self::Query { .. }
            | Self::Repro(_)
            | Self::Diff { .. } => false,
        }
    }

    fn file_mut(&mut self) -> Option<&mut inspect::FileArg> {
        match self {
            #[cfg(feature = "sldprt")]
            Self::Scrub(_) => None,
            Self::Convert { file, .. }
            | Self::Edit { file, .. }
            | Self::Dump { file, .. }
            | Self::Check { file, .. }
            | Self::Measure { file, .. } => Some(file),
            Self::Inspect(args) => args.file_mut(),
            Self::Formats { .. }
            | Self::Dialects { .. }
            | Self::Query { .. }
            | Self::Repro(_)
            | Self::Diff { .. } => None,
        }
    }
}

fn parse_mesh_tolerance(text: &str) -> Result<f64, String> {
    let value: f64 = text
        .parse()
        .map_err(|_| format!("{text} is not a number"))?;
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err(format!("{text} is not finite and greater than 0"))
    }
}

fn parse_density(text: &str) -> Result<cadmpeg_measure::Density, String> {
    let value: f64 = text
        .parse()
        .map_err(|_| format!("{text} is not a number"))?;
    cadmpeg_measure::Density::new(value)
        .ok_or_else(|| format!("{text} is not a finite positive density in kg/m³"))
}

fn parse_relative_floor(text: &str) -> Result<f64, String> {
    let value: f64 = text
        .parse()
        .map_err(|_| format!("{text} is not a number"))?;
    cadmpeg_measure::compare::CompareOptions::new(value)
        .map(|options| options.relative_floor())
        .ok_or_else(|| format!("{text} is not finite, at least 0 and less than 1"))
}

fn main() -> ExitCode {
    #[cfg(unix)]
    sigpipe::reset();
    let mut command = Cli::parse().command;
    commands::reporting::listing::set_verbose(command.verbose());
    let _standard_input = match command
        .file_mut()
        .map(inspect::FileArg::spool_standard_input)
    {
        Some(Ok(spooled)) => spooled,
        Some(Err(error)) => {
            eprintln!("error: {error:#}");
            return ExitCode::from(2);
        }
        None => None,
    };
    let inputs = InputCatalog::with_builtins();
    let result: Result<ExitCode, application::refusal::ApplicationError> = match command {
        #[cfg(feature = "sldprt")]
        Command::Scrub(args) => scrub::run(&args).map_err(Into::into),
        Command::Inspect(inspect::InspectArgs::Bytes(byte_command)) => {
            inspect::run(byte_command).map_err(application::refusal::ApplicationError::from)
        }
        Command::Inspect(inspect::InspectArgs::Summary(args)) => commands::inspect(
            &inputs,
            args.file.path(),
            args.input_format,
            args.json,
            args.report.0.as_ref(),
            args.limits.limits(args.max_input_bytes),
        )
        .map(|()| ExitCode::SUCCESS),
        Command::Dump {
            listing: _,
            file,
            _reject_json: _,
            destinations,
            input_args,
            decode,
        } => commands::dump(
            &inputs,
            file.path(),
            &match destinations.output.0 {
                Some(file) => DestinationPolicy::File(file),
                None => DestinationPolicy::Stdout {
                    allow_binary: false,
                },
            },
            destinations.report.as_ref(),
            input_args.input_format,
            &decode,
        )
        .map(|()| ExitCode::SUCCESS),
        Command::Query { view } => query::run(&inputs, &view).map(|()| ExitCode::SUCCESS),
        Command::Repro(args) => repro::run(&inputs, &args)
            .map(|()| ExitCode::SUCCESS)
            .map_err(application::refusal::ApplicationError::from),
        Command::Check {
            listing: _,
            fragment,
            file,
            json,
            report,
            input_args,
            decode,
        } => {
            let report = report.0;
            if fragment {
                repro::check_fragment(file.path(), json, report.as_ref())
            } else {
                commands::check_cmd(
                    &inputs,
                    file.path(),
                    input_args.input_format,
                    &decode,
                    json,
                    report.as_ref(),
                )
            }
            .map(|()| ExitCode::SUCCESS)
        }
        Command::Diff {
            a,
            b,
            from_a,
            from_b,
            json,
            geometry,
            design,
            geometry_tolerance,
            tsv,
            report,
            decode,
        } => {
            let report = report.0;
            commands::diff(
                &inputs,
                commands::DiffInput {
                    path: &a,
                    forced: from_a,
                },
                commands::DiffInput {
                    path: &b,
                    forced: from_b,
                },
                &decode,
                commands::DiffOutput {
                    json,
                    design,
                    geometry: geometry.then(|| measure::geometry_diff::GeometryArgs {
                        compare: geometry_tolerance
                            .and_then(cadmpeg_measure::compare::CompareOptions::new)
                            .unwrap_or_default(),
                        profile: decode.policy.limits.work_profile(),
                        tsv,
                    }),
                },
                report.as_ref(),
            )
        }
        Command::Convert {
            listing: _,
            file,
            _reject_json: _,
            write,
            full_decode,
            input_args,
            decode,
        } => {
            let (format, conversion) = write.conversion(
                full_decode,
                decode.policy.no_salvage,
                input_args.input_format,
            );
            commands::convert(
                &inputs,
                file.path(),
                format.as_deref(),
                &conversion,
                &decode,
                None,
            )
            .map(|()| ExitCode::SUCCESS)
        }
        Command::Edit {
            listing: _,
            file,
            _reject_json: _,
            write,
            set,
            config,
            scope,
            input_args,
            decode,
        } => {
            let (format, conversion) =
                write.conversion(false, decode.no_salvage, input_args.input_format);
            let request = match config.as_deref() {
                Some(config) => edit::EditRequest::Configuration {
                    config,
                    scope: scope.as_deref(),
                },
                None => edit::EditRequest::Parameters(&set),
            };
            commands::convert(
                &inputs,
                file.path(),
                format.as_deref(),
                &conversion,
                &DecodeArgs {
                    container_only: false,
                    policy: decode,
                },
                Some(&request),
            )
            .map(|()| ExitCode::SUCCESS)
        }
        Command::Measure {
            listing: _,
            file,
            selection,
            history,
            json,
            tsv,
            density,
            mesh,
            chord,
            angle,
            report,
            reject_empty,
            input_args,
            decode,
        } => {
            let report = report.0;
            let depth = if history.needs_design() {
                cadmpeg_core::decode::DecodeDepth::Design
            } else {
                cadmpeg_core::decode::DecodeDepth::Geometry
            };
            measure::measure(
                &inputs,
                &measure::MeasureCommand {
                    density,
                    mesh,
                    chord,
                    angle,
                    path: file.path(),
                    selection: &selection,
                    output: if json {
                        measure::Output::Json
                    } else if tsv {
                        measure::Output::Tsv
                    } else {
                        measure::Output::Text
                    },
                    report: report.as_ref(),
                    forced: input_args.input_format,
                    options: decode.options_for(cadmpeg_core::decode::DecodeDemand::at(depth)),
                    profile: decode.limits.work_profile(),
                    reject_empty,
                    history: &history,
                },
            )
        }
        Command::Formats { json } => print_formats(&inputs, json)
            .map(|()| ExitCode::SUCCESS)
            .map_err(application::refusal::ApplicationError::from),
        Command::Dialects { format, json } => print_dialects(&inputs, format.as_deref(), json)
            .map(|()| ExitCode::SUCCESS)
            .map_err(application::refusal::ApplicationError::from),
    };
    result.unwrap_or_else(|err| {
        eprintln!("error: {err:#}");
        ExitCode::from(err.exit_code())
    })
}
