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
mod reporting;
mod repro;
#[cfg(feature = "sldprt")]
mod scrub;
mod selection;
mod standard_input;
#[cfg(test)]
mod test_support;
mod transcoder;

use std::path::PathBuf;
use std::process::ExitCode;

use cadmpeg_registry::{ForcedInput, InputCatalog};
use clap::{Args, Parser, Subcommand, ValueEnum};
use registry_view::{print_dialects, print_formats};

use crate::application::artifact_store::{OutputDestinations, ReportFile};
use crate::transcoder::{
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
/// a larger one. x86-64 pages are 4 KiB. aarch64 Linux kernels use pages of 4,
/// 16 or 64 KiB, so `.cargo/config.toml` builds it there for 64 KiB.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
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
    /// Operation to perform.
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Clone, Args)]
struct InputArgs {
    /// Treat the input as this format.
    #[arg(
        long,
        visible_alias = "from",
        value_parser = crate::input_format::input_format_parser()
    )]
    input_format: Option<ForcedInput>,
}

/// How much of a report the terminal lists.
#[derive(Debug, Clone, Copy, Args)]
struct ListingArgs {
    /// List each kind of loss, note, and entity count on the terminal.
    /// Without it, one summary line stands for each listing.
    #[arg(short, long)]
    verbose: bool,
}

#[derive(Debug, Clone, Args)]
pub(crate) struct DecodeArgs {
    /// Read the container only; do not decode geometry.
    #[arg(long)]
    container_only: bool,
    #[command(flatten)]
    policy: DecodePolicyArgs,
}

/// The decode policy half of [`DecodeArgs`], without the container-only
/// depth switch.
#[derive(Debug, Clone, Copy, Args)]
pub(crate) struct DecodePolicyArgs {
    /// Fail if required content cannot be decoded. Salvage is off.
    #[arg(long)]
    pub(crate) no_salvage: bool,
    #[command(flatten)]
    pub(crate) limits: LimitArgs,
}

/// The resource ceilings of a read.
#[derive(Debug, Clone, Copy, Args)]
pub(crate) struct LimitArgs {
    /// Resource-limit profile: `desktop` (generous, the default) or `service`
    /// (tight ceilings for unattended use).
    #[arg(id = "limits", long, value_enum, default_value_t = LimitProfile::Desktop)]
    pub(crate) profile: LimitProfile,
    /// Override the profile's maximum number of physical input bytes.
    #[arg(long)]
    pub(crate) max_input_bytes: Option<u64>,
}

impl LimitArgs {
    pub(crate) const fn resource_limits(self) -> cadmpeg_core::decode::ResourceLimits {
        self.profile.limits(self.max_input_bytes)
    }
}

/// The `--missing-states` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum MissingStates {
    /// The current geometry is written exactly.
    GeometryTrue,
    /// The stated run is written with its states; later features follow the
    /// timeline marker rolled back. Where the writer cannot write the state
    /// of the first feature that changes one, the marker stands before that
    /// feature and the file holds no body.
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

/// Which caller-owned resource-limit profile a decode runs under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum LimitProfile {
    /// Generous ceilings for interactive desktop use.
    Desktop,
    /// Tight ceilings for unattended service use.
    Service,
}

impl DecodeArgs {
    pub(crate) fn replay_options(
        &self,
        input_format: Option<ForcedInput>,
    ) -> crate::reporting::CheckReplay {
        crate::reporting::CheckReplay {
            input_format: input_format.map(|forced| forced.name().to_owned()),
            container_only: self.container_only,
            no_salvage: self.policy.no_salvage,
            limits: self.policy.limits.profile.as_str().to_owned(),
            max_input_bytes: self.policy.limits.max_input_bytes,
        }
    }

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
    pub(crate) const DESKTOP: Self = Self {
        no_salvage: false,
        limits: LimitArgs {
            profile: LimitProfile::Desktop,
            max_input_bytes: None,
        },
    };

    pub(crate) fn options_for(
        &self,
        demand: cadmpeg_core::decode::DecodeDemand,
    ) -> cadmpeg_ir::DecodeOptions {
        cadmpeg_ir::DecodeOptions {
            demand,
            policy: cadmpeg_core::decode::DecodePolicy {
                limits: self.limits.resource_limits(),
            },
            strictness: cadmpeg_ir::report::strictness::Strictness {
                pinned: self.no_salvage,
                ..Default::default()
            },
        }
    }
}

impl LimitProfile {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            LimitProfile::Desktop => "desktop",
            LimitProfile::Service => "service",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "desktop" => Some(LimitProfile::Desktop),
            "service" => Some(LimitProfile::Service),
            _ => None,
        }
    }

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

/// The target, destination, and write-policy flags of `convert` and `edit`.
#[derive(Debug, Args)]
struct WriteArgs {
    /// Output format and dialect: `FORMAT`, `FORMAT:DIALECT`, or a bare
    /// dialect of the format the output path implies. Inferred from the
    /// output extension when omitted.
    #[arg(short, long, visible_alias = "to", value_name = "FORMAT[:DIALECT]")]
    format: Option<String>,
    #[command(flatten)]
    destinations: ConversionDestinations,
    /// Run every admission, the check, and the export plan, and write the
    /// report. Write no CAD file, temporary file, or decode sidecar.
    #[arg(long)]
    dry_run: bool,
    #[command(flatten)]
    refusals: WriteRefusals,
    /// Also report the geometry findings of `cadmpeg check` (ring and
    /// pcurve order, orientation, closure). They are warnings or
    /// information and change neither the output nor the exit status, so
    /// the write skips them unless asked.
    #[arg(long)]
    geometry_findings: bool,
    /// Do not write if a loss at or above `--reject-lossy-floor` was
    /// reported. `--reject-lossy=decode` judges this decode's report or
    /// the CADIR read's, `=export` the write's, and the bare flag both. Every scope decodes
    /// the whole source, as `--full-decode` does, so a loss in its design
    /// intent counts.
    #[arg(
        long,
        value_enum,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "any",
        value_name = "SCOPE"
    )]
    reject_lossy: Option<LossyScope>,
    /// The least severity `--reject-lossy` refuses. At `info` a replay
    /// that carries undecoded records (`export:source.carried`) refuses.
    #[arg(
        long,
        value_enum,
        default_value_t = LossyFloor::Info,
        requires = "reject_lossy",
        value_name = "SEVERITY"
    )]
    reject_lossy_floor: LossyFloor,
    /// The form a writer to a target that holds no feature without its
    /// state gives features whose states the document lacks. Every other
    /// target ignores it.
    #[arg(long, value_enum, default_value_t = MissingStates::GeometryTrue)]
    missing_states: MissingStates,
    /// Add the physical records that a simulation needs and the source does
    /// not state: a rigid body with its mass and inertia for each part, a
    /// convex collider for each body, the joint that the mates between two
    /// parts leave, a joint to the world for each grounded part, an
    /// articulation for the parts that joints connect, and a physics scene.
    /// The decode then reads the whole source.
    #[arg(long, help_heading = "Simulation")]
    simulation: bool,
    /// The density in kg/m³ of a body that states none, finite and positive.
    /// Without it, such a body takes 1000 kg/m³ and is reported.
    #[arg(
        long,
        value_name = "VALUE",
        value_parser = parse_density,
        requires = "simulation",
        help_heading = "Simulation"
    )]
    density: Option<cadmpeg_measure::Density>,
}

/// The check results that refuse a write.
#[derive(Debug, Args)]
struct WriteRefusals {
    /// Do not write if the check finds an error in what the output writes
    /// (`export:record.invalid`), or cannot run to its end.
    #[arg(long)]
    reject_errors: bool,
    /// Do not write if the output holds no geometry
    /// (`export:output.empty`).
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
            simulation: self.simulation.then_some(transcoder::Simulation {
                density: self.density,
            }),
            full_decode,
            geometry: if self.geometry_findings {
                cadmpeg_registry::GeometryFindings::All
            } else {
                cadmpeg_registry::GeometryFindings::Declared
            },
            destination: self.destinations.destination,
            report: self.destinations.report,
            forced_input,
            dry_run: self.dry_run,
            verbose: false,
        };
        (self.format, conversion)
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Write a copy with supported `SolidWorks` metadata values removed.
    #[cfg(feature = "sldprt")]
    Scrub(scrub::ScrubArgs),
    /// Convert a CAD file to another format.
    ///
    /// Reads a CAD file, checks it, and writes another format.
    /// The output path's extension selects the format. Pass `--to` when writing to stdout.
    ///
    /// `--to FORMAT:DIALECT` names the output dialect as well as the format.
    /// With no `--to`, a same-format conversion keeps the dialect the input
    /// already is, and a cross-format conversion writes the format's default.
    ///
    /// Convert writes the file and reports its losses. Each `--reject-*` flag
    /// and `--no-salvage` names report entries that refuse the conversion.
    /// `--dry-run` runs the same plan and the same refusals, and writes no
    /// CAD file, temporary file, or decode sidecar.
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
        /// Decode the whole source, design intent included, even when the
        /// output format needs only its geometry.
        #[arg(long, conflicts_with = "container_only")]
        full_decode: bool,
        #[command(flatten)]
        input_args: InputArgs,
        #[command(flatten)]
        decode: DecodeArgs,
        #[command(flatten)]
        listing: ListingArgs,
    },
    /// Edit a parameter or the active configuration, then write the target.
    ///
    /// `--set` and `--config` are mutually exclusive. The output path's
    /// extension selects the format. Pass `--to` when the path has no
    /// recognized extension or when writing to standard output.
    /// Edit decodes the whole source, then checks and writes as `convert`
    /// does: the `--reject-*` flags, `--missing-states`,
    /// `--geometry-findings`, and `--dry-run` act as they do there.
    /// Check `EDIT` in `cadmpeg formats` before selecting a target.
    /// `--set` requires `verified_history`. An `evaluated_only` target
    /// accepts `--config` only if the exported states stay current.
    /// An `unverified_history` target refuses both.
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
        /// Set a parameter to a value. Repeat the flag for each parameter.
        /// `PARAM` is an ID, unique ID suffix, unique parameter name,
        /// or unique `owner.name` from `query params`.
        /// `VALUE` is `true`, `false`, a JSON string, or a number with
        /// an optional unit (`30mm`, `30 mm`, `-3.5 deg`).
        #[arg(
            long,
            value_name = "PARAM=VALUE",
            action = clap::ArgAction::Append,
            conflicts_with = "config"
        )]
        set: Vec<String>,
        /// Make this configuration active. The value is an id, one unique id
        /// suffix, or one unique configuration name.
        #[arg(long, value_name = "ID", conflicts_with = "set")]
        config: Option<String>,
        /// The product definition of `--config`. The value is an id, one
        /// unique id suffix, the source name, or the label. One design scope
        /// selects that scope.
        #[arg(long, value_name = "ID", conflicts_with = "set")]
        scope: Option<String>,
        #[command(flatten)]
        input_args: InputArgs,
        #[command(flatten)]
        decode: DecodePolicyArgs,
        #[command(flatten)]
        listing: ListingArgs,
    },
    /// List read, write, and edit support by format.
    #[command(
        display_order = 8,
        after_help = "Examples:\n  cadmpeg formats\n  cadmpeg formats --json"
    )]
    Formats {
        /// Write the JSON command report to standard output.
        #[arg(long)]
        json: bool,
    },
    /// List the dialects of each format, and what this build does with them.
    ///
    /// The identity registry crossed with the capability registry: which
    /// dialects exist, how well each is read, and which are write targets of
    /// this build's encoders.
    #[command(
        display_order = 9,
        after_help = "Examples:\n  cadmpeg dialects\n  cadmpeg dialects rhino\n  cadmpeg dialects --json\n  cadmpeg dialects step --json"
    )]
    Dialects {
        /// Show only this format's rows.
        format: Option<String>,
        /// Write the JSON command report to standard output.
        #[arg(long)]
        json: bool,
    },
    /// Show what is inside a CAD file.
    ///
    /// Prints the format, container layout, and stored streams.
    /// `inspect features` lists native feature kinds when the reader
    /// provides a bounded scan. Use `query features` for the decoded
    /// timeline, suppression, and state status.
    ///
    /// Byte tools (hex, find, extract, ...) dump raw bytes. They work on any file.
    ///
    /// `query` prints tables from a CAD file or from the JSON that `convert`
    /// and `dump` write. `inspect` reads the CAD file without a decode.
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
    /// Write a CAD file as CADIR JSON.
    ///
    /// CADIR is cadmpeg's JSON form of a model. dump does not check.
    ///
    /// `convert` checks and writes another CAD format. Use dump when you want the JSON.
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
    /// Print a table from a report, CADIR JSON, or a native CAD file.
    ///
    /// `summary`, `counts`, `item`, `group`, `graph`, `join`, `schema file`,
    /// `params`, `features`, `history`, `assembly`, and `dependents` decode a
    /// native CAD file at design depth. `coverage`, `findings`, `losses`, and
    /// `fidelity` read a command report or a decode sidecar. `lowering`
    /// reads the optional `export.lowering` field of a `convert` or `edit`
    /// report. An export without this field gives a header and a note.
    #[command(
        display_order = 7,
        subcommand_help_heading = "Views",
        after_help = "Examples:\n  cadmpeg query losses report.json\n  cadmpeg query lowering report.json\n  cadmpeg query counts corpus/alibre/box.stp\n  cadmpeg query summary corpus/alibre/box.stp"
    )]
    Query {
        /// Table to print.
        #[command(subcommand)]
        view: query::QueryView,
    },
    /// Cut a private-text-stripped fragment for a report finding.
    ///
    /// `--shrink` reduces that fragment while its check still reproduces the
    /// finding signature. It stops when the time budget ends. The result is
    /// not guaranteed to be minimal. Shrinking does not make the fragment
    /// anonymous.
    #[command(after_help = "Examples:\n  \
            cadmpeg check model.cadir.json --report report.json\n  \
            cadmpeg repro --report report.json --finding 0 -o bundle.json\n  \
            cadmpeg repro --report report.json --finding 0 -o bundle.json --shrink\n  \
            cadmpeg repro --report report.json --finding 0 -o bundle.json --shrink --shrink-budget 30")]
    Repro(repro::ReproArgs),
    /// Check a CAD file for errors.
    ///
    /// Accepts a native CAD file or CADIR JSON. The check also measures the
    /// model and warns about face rings listed out of traversal order, faces
    /// whose sense disagrees with their loop winding, and closed bodies whose
    /// volume readings conflict. When its allowance runs out, an info
    /// finding states how many faces and bodies it did not check. These
    /// findings do not change the exit status.
    #[command(
        display_order = 4,
        after_help = "Examples:\n  cadmpeg check part.sldprt"
    )]
    Check {
        /// Read a reproduction bundle and check its fragment document.
        #[arg(
            long,
            conflicts_with_all = [
                "input_format",
                "container_only",
                "no_salvage",
                "limits",
                "max_input_bytes",
            ]
        )]
        fragment: bool,
        #[command(flatten)]
        file: inspect::FileArg,
        /// Write the JSON command report to standard output.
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
    /// Measure a CAD file: carrier parameters, areas, lengths and boxes.
    ///
    /// Accepts a native CAD file or CADIR JSON. Without a face, edge or
    /// surface selector, prints one row per body. Every quantity is measured
    /// with its method and error terms, or unavailable with a reason.
    /// `--evaluation` measures a stored evaluation. `--config` measures a
    /// configuration. Both load at design depth, as does `--reject-stale`.
    /// `--mesh` adds one tessellation row per face.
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
        /// Write the JSON command report to standard output.
        #[arg(long, conflicts_with = "tsv", help_heading = "Output")]
        json: bool,
        /// Write one tab-separated table to standard output.
        #[arg(long, help_heading = "Output")]
        tsv: bool,
        /// Material density in kg/m³, finite and positive. Body rows then
        /// report mass in kg and the inertia tensor about the centroid in
        /// kg·mm².
        #[arg(
            long,
            value_name = "VALUE",
            value_parser = parse_density,
            help_heading = "Measurement"
        )]
        density: Option<cadmpeg_measure::Density>,
        /// Tessellate every body in scope and report each face's mesh. With
        /// `--tsv`, the table holds one row per face mesh.
        #[arg(long, help_heading = "Mesh")]
        mesh: bool,
        /// Chord-deviation tolerance of --mesh, in model length units.
        /// Finite and greater than 0. The default is 0.01.
        #[arg(
            long,
            requires = "mesh",
            value_name = "FLOAT",
            value_parser = parse_mesh_tolerance,
            help_heading = "Mesh"
        )]
        chord: Option<f64>,
        /// Angular tolerance of --mesh, in radians.
        /// Finite and greater than 0. The default is 0.25.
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
        /// Refuse when the document's scope holds no model class
        /// (`measure:output.empty`).
        #[arg(long, help_heading = "Measurement")]
        reject_empty: bool,
        #[command(flatten, next_help_heading = "Input")]
        input_args: InputArgs,
        #[command(flatten, next_help_heading = "Input")]
        decode: DecodePolicyArgs,
        #[command(flatten, next_help_heading = "Output")]
        listing: ListingArgs,
    },
    /// Compare two CAD files.
    ///
    /// Compares decoded geometry and topology of two files.
    /// Accepts native CAD files or CADIR JSON.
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
        /// First CAD file.
        a: PathBuf,
        /// Second CAD file.
        b: PathBuf,
        /// Treat the first file as this format.
        #[arg(
            long,
            value_name = "FORMAT",
            value_parser = crate::input_format::input_format_parser()
        )]
        from_a: Option<ForcedInput>,
        /// Treat the second file as this format.
        #[arg(
            long,
            value_name = "FORMAT",
            value_parser = crate::input_format::input_format_parser()
        )]
        from_b: Option<ForcedInput>,
        /// Write the JSON command report to standard output.
        #[arg(long)]
        json: bool,
        /// Measure every body of both models in model space and compare
        /// them without entity IDs. Exit status follows the geometry verdict.
        #[arg(long, conflicts_with = "container_only")]
        geometry: bool,
        /// Relative floor of the geometry comparison tolerance: finite, at
        /// least 0 and less than 1.
        #[arg(long, requires = "geometry", value_name = "REL", value_parser = parse_relative_floor)]
        geometry_tolerance: Option<f64>,
        /// Compare resolved parameters and features without entity IDs.
        /// Agree means the projections match. It does not prove that an edit
        /// rebuilds both files the same way. The decode reads design depth.
        #[arg(long, conflicts_with = "container_only")]
        design: bool,
        /// Write the geometry comparison table to standard output.
        #[arg(long, requires = "geometry", conflicts_with_all = ["json", "design"])]
        tsv: bool,
        #[command(flatten)]
        report: ReportFile,
        #[command(flatten)]
        decode: DecodeArgs,
    },
}

impl Command {
    /// The input that `-` spools.
    fn file_handle(&mut self) -> Option<&mut inspect::FileArg> {
        match self {
            Self::Convert { file, .. }
            | Self::Edit { file, .. }
            | Self::Dump { file, .. }
            | Self::Check { file, .. }
            | Self::Measure { file, .. } => Some(file),
            Self::Inspect(args) => args.file_mut(),
            #[cfg(feature = "sldprt")]
            Self::Scrub(_) => None,
            Self::Formats { .. }
            | Self::Dialects { .. }
            | Self::Query { .. }
            | Self::Repro(_)
            | Self::Diff { .. } => None,
        }
    }
}

/// Reads a number that `admit` takes, or states that `text` is not `expected`.
fn parse_f64<T>(
    text: &str,
    admit: impl FnOnce(f64) -> Option<T>,
    expected: &str,
) -> Result<T, String> {
    let value = text
        .parse()
        .map_err(|_| format!("{text:?} is not a number"))?;
    admit(value).ok_or_else(|| format!("{text:?} is not {expected}"))
}

fn parse_mesh_tolerance(text: &str) -> Result<f64, String> {
    parse_f64(
        text,
        |value| (value.is_finite() && value > 0.0).then_some(value),
        "finite and greater than 0",
    )
}

fn parse_density(text: &str) -> Result<cadmpeg_measure::Density, String> {
    parse_f64(
        text,
        cadmpeg_measure::Density::new,
        "a finite positive density in kg/m³",
    )
}

fn parse_relative_floor(text: &str) -> Result<f64, String> {
    parse_f64(
        text,
        |value| {
            cadmpeg_measure::compare::CompareOptions::new(value)
                .map(|options| options.relative_floor())
        },
        "finite, at least 0 and less than 1",
    )
}

fn main() -> ExitCode {
    #[cfg(unix)]
    sigpipe::reset();
    let mut command = Cli::parse().command;
    let file = command.file_handle();
    let _standard_input = match file.map(inspect::FileArg::spool_standard_input) {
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
            args.limits.resource_limits(),
        )
        .map(|()| ExitCode::SUCCESS),
        Command::Dump {
            listing,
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
            listing.verbose,
        )
        .map(|()| ExitCode::SUCCESS),
        Command::Query { view } => query::run(&inputs, &view).map(|()| ExitCode::SUCCESS),
        Command::Repro(args) => repro::run(&inputs, &args)
            .map(|()| ExitCode::SUCCESS)
            .map_err(application::refusal::ApplicationError::from),
        Command::Check {
            listing,
            fragment,
            file,
            json,
            report,
            input_args,
            decode,
        } => {
            let report = report.0;
            if fragment {
                repro::check_fragment(file.path(), json, report.as_ref(), listing.verbose)
            } else {
                commands::check_cmd(
                    &inputs,
                    file.path(),
                    input_args.input_format,
                    &decode,
                    json,
                    report.as_ref(),
                    listing.verbose,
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
                        profile: decode.policy.limits.profile.work_profile(),
                        tsv,
                    }),
                },
                report.as_ref(),
            )
        }
        Command::Convert {
            listing,
            file,
            _reject_json: _,
            write,
            full_decode,
            input_args,
            decode,
        } => {
            let (format, mut conversion) = write.conversion(
                full_decode,
                decode.policy.no_salvage,
                input_args.input_format,
            );
            conversion.verbose = listing.verbose;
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
            listing,
            file,
            _reject_json: _,
            write,
            set,
            config,
            scope,
            input_args,
            decode,
        } => {
            let (format, mut conversion) =
                write.conversion(false, decode.no_salvage, input_args.input_format);
            conversion.verbose = listing.verbose;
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
            listing,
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
                    profile: decode.limits.profile.work_profile(),
                    reject_empty,
                    history: &history,
                    verbose: listing.verbose,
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
