// SPDX-License-Identifier: Apache-2.0
//! Named projections over cadmpeg artifacts.
//!
//! `cadmpeg query` reads a decoded CADIR document, a CLI command report, a
//! `<stem>.fidelity.json` decode sidecar, or, for the CADIR views, a native
//! CAD file. It detects which one it was given and prints one named view.
//! Aggregate views print tab-separated rows. `params`, `features`, `history`,
//! `assembly`, and `dependents` print TSV from the typed design. `group`
//! prints TSV counts. `item`, `graph`, and `join` print pretty-printed JSON
//! records (or a TSV projection with `--fields`).
//! It replaces ad-hoc `jq` path exploration: the view names are stable and
//! each view's help states which artifact kinds it accepts.

mod assembly;
mod dependents;
mod document;
mod features;
mod fidelity;
mod graph;
mod group;
mod history;
mod item;
mod join;
mod load;
mod lowering;
mod output;
mod params;
mod schema;
mod schema_infer;
mod semantic;

use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;
use std::fmt;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use cadmpeg_core::dialect::{Admission, DialectLayers, DialectMatch};
use cadmpeg_ir::SourceMeta;
use cadmpeg_registry::InputCatalog;
use clap::{Args, Subcommand};
use serde::de::{IgnoredAny, SeqAccess, Visitor};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use assembly::AssemblyArgs;
use dependents::DependentsArgs;
use features::FeaturesArgs;
use fidelity::FidelityArgs;
use graph::GraphArgs;
use group::GroupArgs;
use history::HistoryArgs;
use item::ItemArgs;
use join::JoinArgs;
use params::ParamsArgs;
use schema::SchemaArgs;

/// One named projection over a cadmpeg JSON artifact.
#[derive(Debug, Subcommand)]
pub(crate) enum QueryView {
    /// Aggregate artifact projections with common input and output arguments.
    #[command(flatten)]
    Aggregate(AggregateView),
    /// Records of one arena, by id or by field value.
    ///
    /// Arena names are the dotted keys from `query counts --json`
    /// (`<home>.<arena>` or `native.<codec>.<arena>`; a unique bare `<arena>`
    /// resolves to its home, including `names` for `design.names`; ambiguous
    /// bare names `features`, `parameters`, and `programs` require
    /// `design.<name>` or `process.<name>`). IDs match exactly, or as a unique
    /// suffix of the JSON-string `id` field. With no IDs, prints the first
    /// record (with a stderr note when more exist), or every record that
    /// matches `--where`; `--head N` prints the first N and `--all` prints every
    /// record.
    /// `--where PATH=VALUE` keeps records whose field equals VALUE and applies
    /// before that limit. Repeat `--where` to require every predicate. `null`,
    /// `true`, `false`, and a finite JSON number are typed (`1` matches
    /// `1.0`). Any other unquoted text is a string. A double-quoted value is a
    /// JSON string (`"true"`, `"null"`, `"42"`). A missing field matches
    /// nothing, including `null`. A path step through an array reads that key
    /// of each element, and the predicate holds when one of the values
    /// matches. A path that reaches no value in any record of the arena is an
    /// error that lists the fields. An ID that exists and fails `--where` is
    /// an error that names the record. An unknown ID keeps the miss error.
    /// Default output is pretty-printed JSON (blank-line separated), not TSV —
    /// nested records do not fit the other views' table convention.
    /// `--fields a,b.c` projects those paths as TSV (null/absent → empty cell;
    /// arrays/objects and paths through arrays → compact JSON; backslash, tab,
    /// newline, and carriage return → `\\`, `\t`, `\n`, `\r`). No match
    /// prints the header and `(no matching records)` on standard error.
    /// Alias: `record` (also `get`).
    #[command(
        visible_alias = "record",
        alias = "get",
        after_help = "Examples:\n  \
          cadmpeg query item doc.json geometry.faces FACE_ID\n  \
          cadmpeg query item doc.json --arena faces FACE_ID\n  \
          cadmpeg query item doc.json --arena coedges --all\n  \
          cadmpeg query item doc.json --arena design.features --where suppressed=true\n  \
          cadmpeg query item --arena faces doc.json --head 5"
    )]
    Item(ItemArgs),
    /// Count records in one arena by the value at `--by PATH`.
    ///
    /// Accepts a CADIR document, a native CAD file, or `-` for a JSON document
    /// on standard input. Arena names match `query item` (positional ARENA or
    /// `--arena ARENA`). A string, number, boolean, and JSON null are
    /// separate groups. `1` and `1.0` share a number group. The string `"1"`
    /// does not. A missing field is `<missing>` (kind `missing`). An array is
    /// `<array>`. An object is `<object>`. A path step through an array reads
    /// that key of each element; a record counts once in each distinct value
    /// it reaches. A path that reaches no value in any record is an error that
    /// lists the fields. Rows sort by count descending, then by kind
    /// (`missing`, `null`, `boolean`, `number`, `string`, `array`, `object`),
    /// then by the value text. `--where` uses the same predicates as
    /// `query item`. TSV columns are `value`, `kind`, and `count`, escaped as
    /// in `query item --fields`. No match prints the header and
    /// `(no matching records)` on standard error. `--json` adds
    /// `total_records`, `matched_records`, and one `groups` entry per value
    /// with `value`, `kind`, and `count`.
    #[command(after_help = "Examples:\n  \
          cadmpeg query group doc.json geometry.coedges --by sense\n  \
          cadmpeg query group doc.json --arena coedges --by sense\n  \
          cadmpeg query group --arena design.features doc.json --by definition.operation.kind")]
    Group(GroupArgs),
    /// Fields of an entity type.
    ///
    /// `query schema types ARENA` prints what this binary's IR types allow — every
    /// field of an arena's element type, which fields are optional, and
    /// every variant of a tagged union; the discriminator of a feature's
    /// operation is `.definition.operation.kind`. Bare `query schema` lists every
    /// `<home>.<arena>` and its element type; `sidecar` prints the
    /// `<stem>.fidelity.json` decode-sidecar shape.
    ///
    /// `--raw` prints the compiled JSON Schema for the neutral document or the
    /// decode sidecar, with no report envelope. It conflicts with `--json`.
    /// An arena filter and `schema file` refuse it.
    ///
    /// Native arena records are per-document. `query schema file FILE [ARENA]`
    /// (or `--arena ARENA`) infers each dotted path's presence, JSON type, an
    /// example, and a `relation` column (`id` / `ref` / `refs`) from the
    /// records (`name  3/4  string`). Unknown arena names list every
    /// addressable arena and its entry count. Which arenas a given document
    /// actually has also comes from `query counts FILE`.
    Schema(SchemaArgs),
    /// Walk identity references from start records.
    ///
    /// Accepts a CADIR document or a native CAD file. Arena names and ID selection match
    /// `query item` (positional ARENA or `--arena ARENA`; `<home>.<arena>`,
    /// `native.<codec>.<arena>`, or a unique bare `<arena>`; suffix IDs;
    /// `--head` when IDs are omitted; omitting IDs and `--head` starts from the
    /// first record with a stderr note when more exist). `--hops N` (default 1) is the
    /// maximum edge length from a start; `0` emits only the starts.
    /// Default walk follows every string that equals another record's `id`
    /// in this document. The record's own `id` is not an outgoing edge.
    /// Array members use the array's path (`links`), not `links.0`; an
    /// array of objects uses the nested field path without indices
    /// (`pcurves.pcurve`). `--follow PATH,...` keeps only those field
    /// paths (exact match). `--reverse` walks incoming references.
    /// Discover follow paths with `query schema file FILE ARENA` (`relation`
    /// column). Arena names come from `query counts`. `--max-paths`
    /// (default 10000) caps explosion: a truncated walk prints a note on
    /// standard error and still exits 0. A record with no string `id`
    /// uses `ARENA#<index>` as its locator and cannot be selected by id.
    ///
    /// `--fields start,path,record.id` projects paths relative to each walk result.
    #[command(after_help = "Examples:\n  \
          cadmpeg query graph doc.json design.features ID --hops 1\n  \
          cadmpeg query graph doc.json --arena faces ID --hops 2\n  \
          cadmpeg query graph doc.json --arena geometry.bodies --head 5 --reverse")]
    Graph(GraphArgs),
    /// Join two arenas on named key paths.
    ///
    /// Accepts one or two CADIR documents or native CAD files. `--left-key` and `--right-key` are
    /// required dotted paths (no default). `--mode matched` (default) is
    /// an inner join (one row per pair). `--mode unmatched` is a left
    /// anti-join. `--mode all` keeps every left record with matching
    /// rights as an array. `--right-file` joins two documents by key
    /// value only. Arena names match `query item`. Discover key paths
    /// with `query schema file FILE ARENA`. This is not SQL: no expressions,
    /// no WHERE, no three-way join.
    ///
    /// `--fields left.id,right.links` projects paths relative to each joined row.
    #[command(after_help = "Examples:\n  \
          cadmpeg query join doc.json model.occurrences model.product_definitions --left-key prototype --right-key id\n  \
          cadmpeg query join doc.json occurrences product_definitions --left-key prototype --right-key id\n  \
          cadmpeg query join left.json design.features native.rhino.unknowns --left-key native_ref --right-key name --right-file right.json")]
    Join(JoinArgs),
    /// One row per parameter.
    ///
    /// `--scope` matches an exact product-definition id, a unique definition
    /// name, or a unique id suffix. `--config` matches an exact configuration
    /// id, a unique configuration name, or a unique id suffix. A configuration
    /// in force supplies the values it states. With none, an arrangement in
    /// force supplies a stated value or expression, and the base parameter
    /// values supply the rest. `driver` is `expression`, `driven`,
    /// `assigned`, or `unset`. `overridden` is `yes` when the selected
    /// configuration or an arrangement in force states the parameter.
    Params(ParamsArgs),
    /// Timeline features in timeline order.
    ///
    /// A feature that no container places is omitted. `suppressed` is `yes`,
    /// `no`, or `unknown`. `status` is `current`, `stale`, `failed`,
    /// `stateless`, or `none`.
    Features(FeaturesArgs),
    /// Current states and stored evaluations.
    ///
    /// Rows follow scope order, then timeline position. `kind` is
    /// `current_state` or `evaluation`. `name` is the name of the feature the
    /// row's position follows. `base_depth` is the length of an evaluation's
    /// base chain, `0` for a current state or an evaluation with no content,
    /// and empty (`null` in JSON) on a cycle or a missing evaluation.
    History(HistoryArgs),
    /// Placed occurrences, or a bill of materials with `--bom`.
    ///
    /// The walk starts at each root product definition, or at the `--scope`
    /// definition. `--config` resolves one configuration and applies to
    /// occurrences whose owner scope holds it. `path` joins the occurrences of
    /// a path with ` > `. `name` is the occurrence name. `transform_kind` is
    /// `identity`, `rigid`, `similarity`, or `affine`. `--bom` prints `count`
    /// and `active_count`.
    Assembly(AssemblyArgs),
    /// What reads a parameter or a feature, or what that seed reads.
    ///
    /// `--parameter` and `--feature` name the seed. Exactly one is required.
    /// `--upstream` lists what the seed reads. The default lists what reads the
    /// seed. `via` is `expression_ref`, `feature_ref`, `state_read`,
    /// `override_ref`, `program_ref`, `transitive`, or `seed`.
    ///
    /// `query graph` walks raw JSON ID fields. `query dependents` resolves
    /// canonical expression `$i` and `@i` references, `StateRead` anchors,
    /// timeline order, owned sketch and sheet rollup, and configuration and
    /// occurrence overrides.
    Dependents(DependentsArgs),
    /// Retained source bytes.
    ///
    /// Validates the sidecar before listing or extracting anything.
    ///
    /// The bare view lists `retained_records` as a table (stream, offset,
    /// bytes, whether the bytes are retained, untyped classes, id) with
    /// annotation counts on standard error. `--stream NAME` reassembles that stream's
    /// retained bytes byte-exactly into `-o FILE` (or stdout with
    /// `--binary-stdout`) — replacing the
    /// `jq '.fidelity.retained_records[].data' | base64 -d` pipeline.
    Fidelity(FidelityArgs),
}

/// Aggregate query views.
#[derive(Debug, Subcommand)]
pub(crate) enum AggregateView {
    /// What this file is.
    ///
    /// Accepts every JSON artifact kind, and a native CAD file. A native file
    /// is decoded at design depth and summarized from that document. Each
    /// source, decode, inspect, or refusal identity is one `*_dialects` JSON
    /// value; export identity is `export_target`. Sidecar summaries state
    /// whether fidelity validation ran. A `measure` report adds its rows per
    /// level and its unavailable values per category.
    Summary(CadirQueryArgs),
    /// Decode coverage counts.
    ///
    /// Accepts a command report or a decode sidecar. Empty coverage is not an error.
    Coverage(QueryArgs),
    /// Check errors and warnings.
    ///
    /// Accepts a command report written by `check` or `convert`. `index` is
    /// the finding's position in the report, the value `repro --finding`
    /// takes.
    Findings(QueryArgs),
    /// What was dropped or reduced.
    ///
    /// Accepts a command report or a decode sidecar.
    Losses(QueryArgs),
    /// Feature lowering rows of an export.
    ///
    /// Reads `export.lowering` from a command report written by `convert` or
    /// `edit`, including a dry-run report. `-` reads standard input. Unknown
    /// keys are ignored. A report with no export section exits 2 and states
    /// the refusal of a refused report. A writer that reports no lowering
    /// prints the header and a note that names the writer. The table is one
    /// row per source feature. `--freeze-boundaries` prints one row per freeze
    /// boundary instead. JSON carries both, with `report_status` and
    /// `report_refusal` of the read report.
    Lowering(lowering::LoweringArgs),
    /// Entity counts.
    ///
    /// Accepts a CADIR document or a native CAD file (arena lengths, including
    /// `native.<codec>` arenas) or a command report (`entity_counts`).
    #[command(visible_alias = "arenas")]
    Counts(CadirQueryArgs),
}

/// Input selection and output format for one report or sidecar view.
#[derive(Debug, Args)]
pub(crate) struct QueryArgs {
    /// JSON file, or `-` for standard input.
    file: PathBuf,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    json: bool,
}

/// Input selection for `summary` and `counts`, which also decode a native CAD file.
#[derive(Debug, Args)]
pub(crate) struct CadirQueryArgs {
    /// CADIR document, native CAD file, or `-` for a JSON artifact on standard input.
    file: PathBuf,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    json: bool,
    /// Native decode selection.
    #[command(flatten)]
    decode: load::QueryDecodeArgs,
}

/// Which artifact kind a JSON file turned out to be.
enum Artifact {
    /// A CLI command report (`--report`/`-o`).
    Report(Box<ReportProbe>),
    /// A decoded CADIR document.
    Cadir(CadirProbe),
    /// A `<stem>.fidelity.json` decode sidecar.
    Sidecar(SidecarProbe),
}

impl Artifact {
    fn kind_name(&self) -> &'static str {
        match self {
            Self::Report(_) => "command report",
            Self::Cadir(_) => "CADIR document",
            Self::Sidecar(_) => "decode sidecar",
        }
    }
}

/// Top-level key sniff. Every field optional; unknown fields ignored.
#[derive(Deserialize)]
struct KindProbe {
    command: Option<String>,
    status: Option<String>,
    ir_version: Option<Value>,
    ir_sha256: Option<String>,
}

/// Lenient shape of a CLI command report. Sections the command did not run
/// are JSON `null`; sections this build does not know stay unparsed.
#[derive(Deserialize)]
struct ReportProbe {
    command: String,
    /// Binary that wrote the report. Optional: not every report carries one.
    #[serde(default)]
    generator: Option<String>,
    /// `ok`, `refused`, or `failed`.
    status: String,
    /// Null on success.
    #[serde(default)]
    refusal: Option<RefusalProbe>,
    #[serde(default)]
    summary: Option<ContainerSummaryProbe>,
    #[serde(default)]
    decode_report: Option<DecodeReportProbe>,
    #[serde(default)]
    read_report: Option<DecodeReportProbe>,
    #[serde(default)]
    sidecar_stale: Option<LossProbe>,
    #[serde(default)]
    inputs: Vec<LoadReportProbe>,
    #[serde(default)]
    check_report: Option<CheckReportProbe>,
    #[serde(default, deserialize_with = "export_section")]
    export: Option<ExportReportProbe>,
    #[serde(default)]
    measure: Option<MeasureProbe>,
    #[serde(default)]
    dry_run: Option<bool>,
    #[serde(default)]
    planned_outputs: Option<Vec<String>>,
    /// The `edit` command's object, one shape per key.
    #[serde(default)]
    edit: Option<BTreeMap<String, SectionShape>>,
    /// Top-level sections this probe does not read, one shape per key.
    #[serde(skip)]
    other_sections: BTreeMap<String, SectionShape>,
}

/// Top-level report keys that [`ReportProbe`] reads, and the envelope keys.
const READ_REPORT_KEYS: &[&str] = &[
    "ir_version",
    "command",
    "generator",
    "status",
    "refusal",
    "summary",
    "decode_report",
    "read_report",
    "sidecar_stale",
    "inputs",
    "check_report",
    "export",
    "measure",
    "dry_run",
    "planned_outputs",
    "edit",
];

/// The shape of one JSON value, read without materializing it.
enum SectionShape {
    Null,
    Array(u64),
    Object(u64),
    Scalar(String),
}

impl SectionShape {
    fn display(&self) -> String {
        match self {
            Self::Null => "null".to_owned(),
            Self::Array(len) => format!("{len} entries"),
            Self::Object(len) => format!("object with {len} fields"),
            Self::Scalar(text) => cell(text),
        }
    }
}

impl<'de> Deserialize<'de> for SectionShape {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ShapeVisitor;

        impl<'de> Visitor<'de> for ShapeVisitor {
            type Value = SectionShape;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON value")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<SectionShape, A::Error> {
                let mut len = 0;
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    len += 1;
                }
                Ok(SectionShape::Array(len))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<SectionShape, A::Error> {
                let mut len = 0;
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {
                    len += 1;
                }
                Ok(SectionShape::Object(len))
            }

            fn visit_unit<E>(self) -> Result<SectionShape, E> {
                Ok(SectionShape::Null)
            }

            fn visit_bool<E>(self, value: bool) -> Result<SectionShape, E> {
                Ok(SectionShape::Scalar(value.to_string()))
            }

            fn visit_i64<E>(self, value: i64) -> Result<SectionShape, E> {
                Ok(SectionShape::Scalar(value.to_string()))
            }

            fn visit_u64<E>(self, value: u64) -> Result<SectionShape, E> {
                Ok(SectionShape::Scalar(value.to_string()))
            }

            fn visit_f64<E>(self, value: f64) -> Result<SectionShape, E> {
                Ok(SectionShape::Scalar(value.to_string()))
            }

            fn visit_str<E>(self, value: &str) -> Result<SectionShape, E> {
                Ok(SectionShape::Scalar(value.to_owned()))
            }
        }

        deserializer.deserialize_any(ShapeVisitor)
    }
}

#[derive(Deserialize)]
struct LoadReportProbe {
    #[serde(default)]
    decode_report: Option<DecodeReportProbe>,
    #[serde(default)]
    read_report: Option<DecodeReportProbe>,
    #[serde(default)]
    sidecar_stale: Option<LossProbe>,
}

/// Lenient measure body: rows are counted, not parsed; unavailable counts
/// keep unknown categories and codes.
#[derive(Deserialize)]
struct MeasureProbe {
    #[serde(default)]
    bodies: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    faces: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    edges: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    surfaces: Vec<serde::de::IgnoredAny>,
    #[serde(default, deserialize_with = "deserialize_measure_document")]
    document: Option<MeasureDocumentProbe>,
}

#[derive(Deserialize)]
struct MeasureDocumentProbe {
    #[serde(default)]
    unavailable: BTreeMap<String, BTreeMap<String, u64>>,
    #[serde(default, deserialize_with = "deserialize_measure_work")]
    work: Option<MeasureWorkProbe>,
}

#[derive(Deserialize)]
struct MeasureWorkProbe {
    #[serde(default, deserialize_with = "deserialize_work_allowance")]
    allowance: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_work_used")]
    used: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_work_exhausted")]
    exhausted: Option<bool>,
}

// The measure report writes each of these keys with a value; a probe of a
// report that leaves one out reads it as absent.
cadmpeg_core::named_optional_field!(
    deserialize_measure_document,
    MeasureDocumentProbe,
    "document"
);
cadmpeg_core::named_optional_field!(deserialize_measure_work, MeasureWorkProbe, "work");
cadmpeg_core::named_optional_field!(deserialize_work_allowance, u64, "allowance");
cadmpeg_core::named_optional_field!(deserialize_work_used, u64, "used");
cadmpeg_core::named_optional_field!(deserialize_work_exhausted, bool, "exhausted");

#[derive(Deserialize)]
struct RefusalProbe {
    #[serde(default)]
    stage: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    dialects: Option<DialectLayers>,
    /// Structured encoder request state and catalog on target refusals.
    /// Keep this lenient so query can project future target-refusal variants.
    #[serde(default)]
    target: Option<Value>,
}

/// Lenient format identity: a classified one states its layers, and an
/// unclassified one its format.
#[derive(Default, Deserialize)]
struct IdentityProbe {
    #[serde(default, deserialize_with = "deserialize_identity_format")]
    format: Option<String>,
    #[serde(default, deserialize_with = "deserialize_identity_dialects")]
    dialects: Option<DialectLayers>,
}

cadmpeg_core::named_optional_field!(deserialize_identity_format, String, "format");
cadmpeg_core::named_optional_field!(deserialize_identity_dialects, DialectLayers, "dialects");

impl IdentityProbe {
    fn format(&self) -> Option<&str> {
        let classified = self
            .dialects
            .as_ref()
            .map(|layers| layers.primary().format());
        classified.or(self.format.as_deref())
    }
}

#[derive(Deserialize)]
struct ContainerSummaryProbe {
    #[serde(default)]
    identity: IdentityProbe,
    #[serde(default)]
    losses: Vec<LossProbe>,
}

/// The export section, which only a JSON object states; a value of another
/// type states no section.
fn export_section<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<ExportReportProbe>, D::Error> {
    match Option::<Value>::deserialize(deserializer)? {
        Some(section @ Value::Object(_)) => json::from_value(section)
            .map(Some)
            .map_err(serde::de::Error::custom),
        _ => Ok(None),
    }
}

#[derive(Deserialize)]
struct ExportReportProbe {
    #[serde(default)]
    identity: Option<ExportIdentityProbe>,
    #[serde(default)]
    losses: Vec<LossProbe>,
    /// Read by `query lowering` alone, so a malformed value fails only that view.
    #[serde(default)]
    lowering: Option<Value>,
}

#[derive(cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ExportIdentityProbe {
    Cadir {},
    Native { target: String },
}

/// Lenient decode report: enum-valued fields read as strings so future
/// severities and loss kinds do not break projection.
#[derive(Deserialize)]
struct DecodeReportProbe {
    #[serde(default)]
    identity: IdentityProbe,
    #[serde(default)]
    transfer: Option<DecodeTransferProbe>,
    #[serde(default)]
    coverage: BTreeMap<String, u64>,
    #[serde(default)]
    losses: Vec<LossProbe>,
}

/// Lenient decode-transfer state: the tag reads as a string so a future state
/// does not break projection.
#[derive(Deserialize)]
struct DecodeTransferProbe {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    geometry_transferred: Option<bool>,
}

#[derive(Deserialize)]
struct CheckReportProbe {
    #[serde(default, deserialize_with = "deserialize_check_coverage")]
    coverage: Option<ValidationCoverageProbe>,
    #[serde(default)]
    entity_counts: BTreeMap<String, u64>,
    #[serde(default)]
    findings: Vec<FindingProbe>,
}

cadmpeg_core::named_optional_field!(
    deserialize_check_coverage,
    ValidationCoverageProbe,
    "coverage"
);

#[derive(Deserialize)]
struct ValidationCoverageProbe {
    #[serde(default)]
    excluded_classes: Vec<String>,
    #[serde(default)]
    omitted: Vec<String>,
    #[serde(default)]
    skipped_native: Vec<String>,
}

#[derive(Deserialize)]
struct FindingProbe {
    #[serde(default)]
    check: Option<String>,
    #[serde(default)]
    rule: Option<String>,
    #[serde(default)]
    severity: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    entity: Option<String>,
}

#[derive(Deserialize, PartialEq, Eq)]
struct LossProbe {
    #[serde(default)]
    code: Option<LossCodeProbe>,
    #[serde(default)]
    severity: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    count: Option<u64>,
}

/// Wire loss code: `{ kind: "namespaced", value: { namespace, code, kind } }`
/// or `{ kind: "shared", value: { kind } }`; the loss taxonomy is not
/// projected.
#[derive(Deserialize, PartialEq, Eq)]
struct LossCodeProbe {
    value: LossCodeValueProbe,
}

cadmpeg_core::named_optional_field!(deserialize_loss_namespace, String, "namespace");
cadmpeg_core::named_optional_field!(deserialize_loss_code, String, "code");
cadmpeg_core::named_optional_field!(deserialize_loss_kind, String, "kind");

#[derive(Deserialize, PartialEq, Eq)]
struct LossCodeValueProbe {
    #[serde(default, deserialize_with = "deserialize_loss_namespace")]
    namespace: Option<String>,
    #[serde(default, deserialize_with = "deserialize_loss_code")]
    code: Option<String>,
    #[serde(default, deserialize_with = "deserialize_loss_kind")]
    kind: Option<String>,
}

impl LossCodeProbe {
    /// The code as `--reject-*` refusals and the terminal listing name it.
    fn display(&self) -> String {
        match (&self.value.namespace, &self.value.code) {
            (Some(namespace), Some(code)) => {
                cadmpeg_ir::report::strictness::code_name_in(namespace, code)
            }
            _ => cadmpeg_ir::report::strictness::code_name_in(
                "shared",
                self.value.kind.as_deref().unwrap_or_default(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{push_dialect_layers_summary, DecodeReportProbe};
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn summary_cells_keep_text_and_json_distinct_from_field_names() {
        let text = super::SummaryCell::from("not JSON".to_owned());
        let structured = super::SummaryCell::from(
            serde_json::value::to_raw_value(&cadmpeg_core::json!({"a": 1})).unwrap(),
        );
        let rows = std::collections::BTreeMap::from([
            ("ordinary_dialects", text),
            ("other_name", structured),
        ]);
        let value = json::to_value(&rows).unwrap();
        assert_eq!(value["ordinary_dialects"], "not JSON");
        assert_eq!(value["other_name"], cadmpeg_core::json!({"a": 1}));
    }

    #[test]
    fn decode_summary_names_every_extra_dialect_layer() {
        let decode: DecodeReportProbe = json::from_value(cadmpeg_core::json!({
            "identity": {
                "kind": "classified",
                "dialects": {
                    "primary": {
                        "dialect": "f3d:archive-2",
                        "declared": {"manifest_version": "2"},
                        "admission": {"kind": "admitted"}
                    },
                    "extra": [{
                        "dialect": "acis:sab-22300",
                        "declared": {"save_format": "22300"},
                        "admission": {"kind": "unverified", "using": "sab-22200"},
                        "instance": "member:model.sab"
                    }]
                }
            }
        }))
        .unwrap();
        let mut rows = Vec::new();

        push_dialect_layers_summary(&mut rows, "decode", decode.identity.dialects.as_ref())
            .unwrap();
        let json_only = rows
            .iter()
            .filter_map(|(key, value)| match value {
                super::SummaryCell::JsonOnly(value) => Some((key.as_str(), value.get())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            json_only,
            [(
                "decode_dialects",
                r#"{"primary":{"format":"f3d","dialect":"f3d:archive-2","declared":{"manifest_version":"2"},"admission":"admitted"},"extra":[{"format":"acis","dialect":"acis:sab-22300","declared":{"save_format":"22300"},"admission":{"unverified":{"using":"acis:sab-22200"}},"instance":"member:model.sab"}]}"#
            )]
        );
        let tsv = rows
            .iter()
            .filter(|(_, value)| !matches!(value, super::SummaryCell::JsonOnly(_)))
            .map(|(key, value)| (key.clone(), value.tsv()))
            .collect::<Vec<_>>();

        assert_eq!(
            tsv,
            [
                ("decode_dialect_layers".to_owned(), "2".to_owned()),
                ("decode_dialect_format".to_owned(), "f3d".to_owned()),
                ("decode_dialect".to_owned(), "f3d:archive-2".to_owned()),
                ("decode_dialect_admission".to_owned(), "admitted".to_owned()),
                (
                    "decode_dialect_declared".to_owned(),
                    "manifest_version=2".to_owned()
                ),
                (
                    "decode_dialect_extra".to_owned(),
                    "acis:sab-22300".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn json_payload_start_skips_a_leading_utf8_bom() {
        use std::io::Cursor;

        let mut bom = Cursor::new([0xEF, 0xBB, 0xBF, b'{', b'}']);
        assert_eq!(super::json_payload_start(&mut bom).unwrap(), 3);
        assert_eq!(bom.position(), 3);

        let mut plain = Cursor::new(*b"{\"a\":1}");
        assert_eq!(super::json_payload_start(&mut plain).unwrap(), 0);
        assert_eq!(plain.position(), 0);

        let mut partial = Cursor::new([0xEF, 0xBB]);
        assert_eq!(super::json_payload_start(&mut partial).unwrap(), 0);
        assert_eq!(partial.position(), 0);
    }
}

/// Lenient CADIR document probe: arena contents are counted, never
/// materialized, so a large document costs one parse pass and no entity
/// allocation. [`sniff_kind`] has already gated `ir_version` on this build's
/// [`cadmpeg_ir::IR_VERSION`].
#[derive(Deserialize)]
struct CadirProbe {
    ir_version: String,
    #[serde(default)]
    source: Option<SourceMeta>,
    #[serde(default)]
    geometry: BTreeMap<String, ArenaLen>,
    #[serde(default)]
    model: BTreeMap<String, ArenaLen>,
    #[serde(default)]
    design: BTreeMap<String, ArenaLen>,
    #[serde(default)]
    process: BTreeMap<String, ArenaLen>,
    #[serde(default)]
    native: BTreeMap<String, BTreeMap<String, ArenaLen>>,
}

impl CadirProbe {
    /// The arena homes in wire order, each with its arenas.
    fn homes(&self) -> [(&'static str, &BTreeMap<String, ArenaLen>); 4] {
        [
            ("geometry", &self.geometry),
            ("model", &self.model),
            ("design", &self.design),
            ("process", &self.process),
        ]
    }
}

/// Bounded decode-sidecar projection. Retained payload bytes are not
/// materialized.
#[derive(Deserialize)]
struct SidecarProbe {
    #[serde(default)]
    report: Option<DecodeReportProbe>,
}

/// Length of a JSON array, counted without materializing its elements.
/// A non-array value counts as zero instead of failing the projection.
struct ArenaLen(u64);

impl<'de> Deserialize<'de> for ArenaLen {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LenVisitor;

        impl<'de> Visitor<'de> for LenVisitor {
            type Value = ArenaLen;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an arena array")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ArenaLen, A::Error> {
                let mut len = 0;
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    len += 1;
                }
                Ok(ArenaLen(len))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<ArenaLen, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(ArenaLen(0))
            }

            fn visit_unit<E>(self) -> Result<ArenaLen, E> {
                Ok(ArenaLen(0))
            }

            fn visit_bool<E>(self, _: bool) -> Result<ArenaLen, E> {
                Ok(ArenaLen(0))
            }

            fn visit_i64<E>(self, _: i64) -> Result<ArenaLen, E> {
                Ok(ArenaLen(0))
            }

            fn visit_u64<E>(self, _: u64) -> Result<ArenaLen, E> {
                Ok(ArenaLen(0))
            }

            fn visit_f64<E>(self, _: f64) -> Result<ArenaLen, E> {
                Ok(ArenaLen(0))
            }

            fn visit_str<E>(self, _: &str) -> Result<ArenaLen, E> {
                Ok(ArenaLen(0))
            }
        }

        deserializer.deserialize_any(LenVisitor)
    }
}

/// Runs one query view against one artifact file.
pub(crate) fn run(
    inputs: &InputCatalog,
    view: &QueryView,
) -> Result<(), crate::application::refusal::ApplicationError> {
    match view {
        QueryView::Aggregate(view) => run_aggregate(inputs, view),
        QueryView::Item(args) => item::run(inputs, args),
        QueryView::Group(args) => group::run(inputs, args),
        QueryView::Schema(args) => schema::run(inputs, args),
        QueryView::Graph(args) => graph::run(inputs, args),
        QueryView::Join(args) => join::run(inputs, args),
        QueryView::Params(args) => params::run(inputs, args),
        QueryView::Features(args) => features::run(inputs, args),
        QueryView::History(args) => history::run(inputs, args),
        QueryView::Assembly(args) => assembly::run(inputs, args),
        QueryView::Dependents(args) => dependents::run(inputs, args),
        QueryView::Fidelity(args) => fidelity::run(inputs, &args.file, args.mode()?)
            .map_err(crate::application::refusal::ApplicationError::from),
    }
}

fn run_aggregate(
    inputs: &InputCatalog,
    view: &AggregateView,
) -> Result<(), crate::application::refusal::ApplicationError> {
    match view {
        AggregateView::Summary(args) => run_summary(inputs, args),
        AggregateView::Counts(args) => run_counts(inputs, args),
        AggregateView::Coverage(args) => run_report(
            inputs,
            args,
            "coverage",
            "a command report or a .fidelity.json decode sidecar",
            "cadmpeg convert FILE --to cadir --dry-run --report - | cadmpeg query coverage -",
            coverage,
        ),
        AggregateView::Findings(args) => run_report(
            inputs,
            args,
            "findings",
            "a command report written by `check` or `convert`",
            "cadmpeg check FILE --json | cadmpeg query findings -",
            findings,
        ),
        AggregateView::Losses(args) => run_report(
            inputs,
            args,
            "losses",
            "a command report or a .fidelity.json decode sidecar",
            "cadmpeg convert FILE --to cadir --dry-run --report - | cadmpeg query losses -",
            losses,
        ),
        AggregateView::Lowering(args) => lowering::run(inputs, args),
    }
}

fn run_report(
    inputs: &InputCatalog,
    args: &QueryArgs,
    view: &str,
    accepts: &str,
    produce: &str,
    project: fn(&Artifact, bool) -> Result<()>,
) -> Result<(), crate::application::refusal::ApplicationError> {
    use crate::application::refusal::ApplicationError;
    load::refuse_native(inputs, &args.file, view, accepts, produce)
        .map_err(ApplicationError::from)?;
    let bytes = read_input(&args.file).map_err(ApplicationError::from)?;
    let artifact = detect(&bytes, &args.file).map_err(ApplicationError::from)?;
    project(&artifact, args.json).map_err(ApplicationError::from)
}

fn run_summary(
    inputs: &InputCatalog,
    args: &CadirQueryArgs,
) -> Result<(), crate::application::refusal::ApplicationError> {
    use crate::application::refusal::ApplicationError;
    match load::load_query_input(inputs, &args.file, &args.decode)? {
        load::QueryInput::Json(bytes) => {
            let artifact = detect(&bytes, &args.file).map_err(ApplicationError::from)?;
            summary(&artifact, args.json).map_err(ApplicationError::from)
        }
        load::QueryInput::Native(document) => {
            summary_document(&document, args.json).map_err(ApplicationError::from)
        }
    }
}

fn run_counts(
    inputs: &InputCatalog,
    args: &CadirQueryArgs,
) -> Result<(), crate::application::refusal::ApplicationError> {
    use crate::application::refusal::ApplicationError;
    if args.file != Path::new("-") && args.decode.input_format.is_none() {
        let len = std::fs::metadata(&args.file)
            .with_context(|| format!("reading {}", args.file.display()))
            .map_err(ApplicationError::from)?
            .len();
        if len > MAX_QUERY_INPUT_BYTES && load::is_json_artifact(inputs, &args.file, &args.decode)?
        {
            return counts_large_file(args).map_err(ApplicationError::from);
        }
    }
    match load::load_query_input(inputs, &args.file, &args.decode)? {
        load::QueryInput::Json(bytes) => {
            let artifact = detect(&bytes, &args.file).map_err(ApplicationError::from)?;
            counts(&artifact, args.json).map_err(ApplicationError::from)
        }
        load::QueryInput::Native(document) => {
            print_count_rows(&load::arena_counts(&document.ir), args.json)
                .map_err(ApplicationError::from)
        }
    }
}

// resource-cap: MAX_QUERY_INPUT_BYTES = N
const MAX_QUERY_INPUT_BYTES: u64 = 256 * 1024 * 1024;
// resource-cap: MAX_COUNTS_INPUT_BYTES = N
const MAX_COUNTS_INPUT_BYTES: u64 = 1024 * 1024 * 1024;

fn counts_large_file(args: &CadirQueryArgs) -> Result<()> {
    let file = std::fs::File::open(&args.file)
        .with_context(|| format!("reading {}", args.file.display()))?;
    if file.metadata()?.len() > MAX_COUNTS_INPUT_BYTES {
        bail!(
            "{} exceeds the query counts input limit of 1 GiB",
            args.file.display()
        );
    }
    let mut reader = BufReader::new(file);
    let start = json_payload_start(&mut reader)?;
    let sniff: KindProbe = serde_json::from_reader(&mut reader)
        .with_context(|| format!("parsing {}", args.file.display()))?;
    let kind = classify_kind(&sniff, &args.file)?;
    reader.seek(SeekFrom::Start(start))?;
    let artifact = match kind {
        ArtifactKind::Report => Artifact::Report(Box::new(serde_json::from_reader(&mut reader)?)),
        ArtifactKind::Cadir => Artifact::Cadir(serde_json::from_reader(&mut reader)?),
        ArtifactKind::Sidecar => Artifact::Sidecar(serde_json::from_reader(&mut reader)?),
    };
    counts(&artifact, args.json)
}

fn read_input(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if path == Path::new("-") {
        std::io::copy(
            &mut std::io::stdin().lock().take(MAX_QUERY_INPUT_BYTES + 1),
            &mut bytes,
        )
        .context("reading standard input")?;
    } else {
        let file =
            std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
        if file.metadata()?.len() > MAX_QUERY_INPUT_BYTES {
            bail!(
                "{} exceeds the query input limit of 256 MiB",
                path.display()
            );
        }
        std::io::copy(&mut file.take(MAX_QUERY_INPUT_BYTES + 1), &mut bytes)
            .with_context(|| format!("reading {}", path.display()))?;
    }
    if u64::try_from(bytes.len())? > MAX_QUERY_INPUT_BYTES {
        bail!(
            "{} exceeds the query input limit of 256 MiB",
            path.display()
        );
    }
    strip_leading_utf8_bom(&mut bytes);
    Ok(bytes)
}

/// Length of a leading UTF-8 BOM, or zero when `bytes` has none.
fn leading_utf8_bom_len(bytes: &[u8]) -> usize {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    }
}

fn strip_leading_utf8_bom(bytes: &mut Vec<u8>) {
    let bom = leading_utf8_bom_len(bytes);
    if bom != 0 {
        bytes.drain(..bom);
    }
}

/// Byte offset of the JSON text, after a leading UTF-8 BOM.
fn json_payload_start(reader: &mut (impl Read + Seek)) -> Result<u64> {
    let mut prefix = [0u8; 3];
    let mut filled = 0;
    while filled < prefix.len() {
        match reader.read(&mut prefix[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    let start = u64::try_from(leading_utf8_bom_len(&prefix[..filled]))?;
    reader.seek(SeekFrom::Start(start))?;
    Ok(start)
}

/// Artifact kind decided from top-level keys alone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArtifactKind {
    Report,
    Cadir,
    Sidecar,
}

/// Decides the artifact kind from top-level keys and gates every artifact
/// on this build's `IR_VERSION`.
///
/// The sniff skips every value it does not name, so a view that goes on to
/// materialize the document pays for one body parse, not two.
pub(super) fn sniff_kind(bytes: &[u8], path: &Path) -> Result<ArtifactKind> {
    let sniff: KindProbe = json::from_slice(bytes).with_context(|| {
        format!(
            "{} is not a JSON object; query reads a command report (--report/-o), \
             a decoded CADIR document, or a .fidelity.json decode sidecar",
            path.display()
        )
    })?;
    classify_kind(&sniff, path)
}

fn classify_kind(sniff: &KindProbe, path: &Path) -> Result<ArtifactKind> {
    let kind = if sniff.command.is_some() && sniff.status.is_some() {
        ArtifactKind::Report
    } else if sniff.ir_sha256.is_some() {
        ArtifactKind::Sidecar
    } else if sniff.ir_version.is_some() {
        ArtifactKind::Cadir
    } else {
        bail!(
            "{} is JSON but not a recognized artifact; query reads a command report \
             (top-level `command` and `status`), a decoded CADIR document \
             (`ir_version`), or a .fidelity.json decode sidecar (`ir_sha256`)",
            path.display()
        )
    };
    gate_ir_version(sniff, path)?;
    Ok(kind)
}

fn gate_ir_version(sniff: &KindProbe, path: &Path) -> Result<()> {
    let found = sniff.ir_version.as_ref().and_then(Value::as_str);
    if found != Some(cadmpeg_ir::IR_VERSION) {
        bail!(
            "{} has ir_version {}; this build reads ir_version {}",
            path.display(),
            found.unwrap_or("<absent or non-string>"),
            cadmpeg_ir::IR_VERSION
        );
    }
    Ok(())
}

fn detect(bytes: &[u8], path: &Path) -> Result<Artifact> {
    match sniff_kind(bytes, path)? {
        ArtifactKind::Report => {
            let mut report: ReportProbe = json::from_slice(bytes)
                .with_context(|| format!("parsing the command report {}", path.display()))?;
            let mut sections: BTreeMap<String, SectionShape> = json::from_slice(bytes)
                .with_context(|| format!("parsing the command report {}", path.display()))?;
            sections.retain(|key, _| !READ_REPORT_KEYS.contains(&key.as_str()));
            report.other_sections = sections;
            Ok(Artifact::Report(Box::new(report)))
        }
        ArtifactKind::Cadir => {
            let cadir: CadirProbe = json::from_slice(bytes)
                .with_context(|| format!("parsing the CADIR document {}", path.display()))?;
            Ok(Artifact::Cadir(cadir))
        }
        ArtifactKind::Sidecar => {
            let sidecar: SidecarProbe = json::from_slice(bytes).with_context(|| {
                format!(
                    "decode sidecar report is unread by this build: {}",
                    path.display()
                )
            })?;
            Ok(Artifact::Sidecar(sidecar))
        }
    }
}

/// One TSV cell: a backslash, tab, newline, and carriage return become
/// `\\`, `\t`, `\n`, and `\r`, so distinct texts stay distinct.
pub(crate) fn cell(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

fn opt(text: Option<&String>) -> String {
    text.map(|value| cell(value)).unwrap_or_default()
}

/// Prints one view as the shared command-report envelope:
/// `{"command": "query", "status": "ok", "view": <name>, "payload": <...>}`.
/// The view name is a value, never a top-level key.
fn print_json(view: &str, payload: impl Serialize) -> Result<()> {
    #[derive(Serialize)]
    struct Body<'a, T> {
        payload: T,
        view: &'a str,
    }
    impl<T: Serialize> crate::commands::reporting::ReportBody for Body<'_, T> {}
    println!(
        "{}",
        crate::commands::reporting::command_report_json("query", Body { payload, view })?
    );
    Ok(())
}

/// Text cells retain their display spelling; structured cells retain admitted JSON.
/// A JSON-only cell repeats flat rows as one value and is left out of the table.
#[derive(Serialize)]
#[serde(untagged)]
enum SummaryCell {
    Text(String),
    Structured(Box<serde_json::value::RawValue>),
    JsonOnly(Box<serde_json::value::RawValue>),
}

impl From<String> for SummaryCell {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<Box<serde_json::value::RawValue>> for SummaryCell {
    fn from(value: Box<serde_json::value::RawValue>) -> Self {
        Self::Structured(value)
    }
}

impl SummaryCell {
    /// The TSV cell: text as is, and a structured value flattened to
    /// comma-separated elements and `key=value` fields. `--json` keeps the
    /// structure.
    fn tsv(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Structured(value) | Self::JsonOnly(value) => {
                json::from_slice::<serde_json::Value>(value.get().as_bytes())
                    .map_or_else(|_| cell(value.get()), |value| flat_cell(&value))
            }
        }
    }
}

fn flat_cell(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "null".to_owned(),
        serde_json::Value::String(text) => cell(text),
        serde_json::Value::Array(items) => {
            items.iter().map(flat_cell).collect::<Vec<_>>().join(",")
        }
        serde_json::Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| format!("{}={}", cell(key), flat_cell(value)))
            .collect::<Vec<_>>()
            .join(","),
        other => other.to_string(),
    }
}

fn counts_json(map: &BTreeMap<String, u64>) -> serde_json::Value {
    cadmpeg_core::json!(map)
}

fn summary(artifact: &Artifact, json_output: bool) -> Result<()> {
    let mut rows: Vec<(String, SummaryCell)> =
        vec![("kind".to_owned(), artifact.kind_name().to_owned().into())];
    match artifact {
        Artifact::Report(report) => {
            rows.push(("command".to_owned(), cell(&report.command).into()));
            rows.push(("status".to_owned(), cell(&report.status).into()));
            if let Some(refusal) = &report.refusal {
                if let Some(stage) = &refusal.stage {
                    rows.push(("refusal_stage".to_owned(), cell(stage).into()));
                }
                if let Some(code) = &refusal.code {
                    rows.push(("refusal_code".to_owned(), cell(code).into()));
                }
                if let Some(message) = &refusal.message {
                    rows.push(("refusal_message".to_owned(), cell(message).into()));
                }
                push_dialect_layers_summary(&mut rows, "refusal", refusal.dialects.as_ref())?;
                if let Some(target) = &refusal.target {
                    rows.push((
                        "refusal_target".to_owned(),
                        serde_json::value::to_raw_value(target)?.into(),
                    ));
                }
            }
            if let Some(generator) = &report.generator {
                rows.push(("generator".to_owned(), cell(generator).into()));
            }
            if let Some(summary) = &report.summary {
                if let Some(format) = summary.identity.format() {
                    rows.push(("inspect_format".to_owned(), cell(format).into()));
                }
                push_dialect_layers_summary(
                    &mut rows,
                    "inspect",
                    summary.identity.dialects.as_ref(),
                )?;
            }
            match &report.decode_report {
                Some(decode) => push_decode_summary(&mut rows, decode, true)?,
                None => rows.push(("decode_report".to_owned(), "null".to_owned().into())),
            }
            match &report.check_report {
                Some(validation) => {
                    rows.push((
                        "findings".to_owned(),
                        format!(
                            "{} ({} error, {} warning)",
                            validation.findings.len(),
                            count_severity(&validation.findings, &["error", "blocking"]),
                            count_severity(&validation.findings, &["warning"]),
                        )
                        .into(),
                    ));
                    if let Some(coverage) = &validation.coverage {
                        rows.push(("check_coverage".to_owned(), "partial".to_owned().into()));
                        for (key, values) in [
                            ("check_excluded_classes", &coverage.excluded_classes),
                            ("check_omitted", &coverage.omitted),
                            ("check_skipped_native", &coverage.skipped_native),
                        ] {
                            if !values.is_empty() {
                                rows.push((
                                    key.to_owned(),
                                    serde_json::value::to_raw_value(values)?.into(),
                                ));
                            }
                        }
                    }
                    rows.push((
                        "entity_count_rows".to_owned(),
                        validation.entity_counts.len().to_string().into(),
                    ));
                }
                None => rows.push(("check_report".to_owned(), "null".to_owned().into())),
            }
            if let Some(measure) = &report.measure {
                push_measure_summary(&mut rows, measure);
            }
            if let Some(dry_run) = report.dry_run {
                rows.push(("dry_run".to_owned(), dry_run.to_string().into()));
            }
            if let Some(planned) = &report.planned_outputs {
                rows.push((
                    "planned_outputs".to_owned(),
                    serde_json::value::to_raw_value(planned)?.into(),
                ));
            }
            for (key, shape) in report.edit.iter().flatten() {
                rows.push((format!("edit.{}", cell(key)), shape.display().into()));
            }
            for (key, shape) in &report.other_sections {
                rows.push((format!("section.{}", cell(key)), shape.display().into()));
            }
            if let Some(export) = &report.export {
                let (payload, target) = match &export.identity {
                    Some(ExportIdentityProbe::Cadir {}) => (Some("cadir"), None),
                    Some(ExportIdentityProbe::Native { target }) => {
                        (Some("native"), Some(target.as_str()))
                    }
                    None => (None, None),
                };
                if let Some(payload) = payload {
                    rows.push(("export_payload".to_owned(), cell(payload).into()));
                }
                rows.push((
                    "export_target".to_owned(),
                    target.map_or_else(|| "null".to_owned(), cell).into(),
                ));
                rows.push((
                    "export_losses".to_owned(),
                    export.losses.len().to_string().into(),
                ));
            }
        }
        Artifact::Cadir(cadir) => {
            rows.push(("ir_version".to_owned(), cell(&cadir.ir_version).into()));
            match &cadir.source {
                Some(source) => {
                    rows.push(("source_format".to_owned(), cell(source.format()).into()));
                    push_dialect_layers_summary(&mut rows, "source", source.dialects())?;
                }
                None => rows.push(("source".to_owned(), "null".to_owned().into())),
            }
            for (home, arenas) in cadir.homes() {
                rows.push((format!("{home}_arenas"), arenas.len().to_string().into()));
                rows.push((
                    format!("{home}_entities"),
                    arenas
                        .values()
                        .map(|len| len.0)
                        .sum::<u64>()
                        .to_string()
                        .into(),
                ));
            }
            for (namespace, arenas) in &cadir.native {
                rows.push((
                    format!("native.{namespace}.arenas"),
                    arenas.len().to_string().into(),
                ));
                rows.push((
                    format!("native.{namespace}.entities"),
                    arenas
                        .values()
                        .map(|len| len.0)
                        .sum::<u64>()
                        .to_string()
                        .into(),
                ));
            }
        }
        Artifact::Sidecar(sidecar) => {
            rows.push((
                "sidecar_fidelity_validation".to_owned(),
                "not_run".to_owned().into(),
            ));
            match &sidecar.report {
                Some(decode) => push_decode_summary(&mut rows, decode, true)?,
                None => rows.push(("report".to_owned(), "null".to_owned().into())),
            }
        }
    }
    emit_summary(rows, json_output)
}

fn summary_document(
    document: &crate::application::document::LoadedDocument,
    json_output: bool,
) -> Result<()> {
    let ir = &document.ir;
    let mut rows: Vec<(String, SummaryCell)> = vec![
        ("kind".to_owned(), "CADIR document".to_owned().into()),
        ("ir_version".to_owned(), cell(ir.ir_version()).into()),
    ];
    match ir.source.as_ref() {
        Some(source) => {
            rows.push(("source_format".to_owned(), cell(source.format()).into()));
            push_dialect_layers_summary(&mut rows, "source", source.dialects())?;
        }
        None => rows.push(("source".to_owned(), "null".to_owned().into())),
    }
    if let Some(report) = document.decode_report() {
        let decode: DecodeReportProbe =
            json::from_value(json::to_value(report)?).context("reading the decode report")?;
        let source_dialects = ir.source.as_ref().and_then(SourceMeta::dialects);
        let distinct = decode.identity.dialects.as_ref() != source_dialects;
        push_decode_summary(&mut rows, &decode, distinct)?;
    }
    let counts = load::arena_counts(ir);
    for home in cadmpeg_ir::ArenaHome::ALL {
        let name = home.as_str();
        let matched: Vec<_> = counts.iter().filter(|row| row.0 == name).collect();
        let entities = matched.iter().map(|row| row.2).sum::<u64>();
        rows.push((format!("{name}_arenas"), matched.len().to_string().into()));
        rows.push((format!("{name}_entities"), entities.to_string().into()));
    }
    for (codec, namespace) in &ir.native.0 {
        let arenas = namespace.arenas();
        let entities = arenas
            .values()
            .map(|records| cadmpeg_core::decode::u64_from_index(records.len()))
            .sum::<u64>();
        let codec = codec.as_str();
        rows.push((
            format!("native.{codec}.arenas"),
            arenas.len().to_string().into(),
        ));
        rows.push((
            format!("native.{codec}.entities"),
            entities.to_string().into(),
        ));
    }
    emit_summary(rows, json_output)
}

fn emit_summary(rows: Vec<(String, SummaryCell)>, json_output: bool) -> Result<()> {
    if json_output {
        let map = rows.into_iter().collect::<BTreeMap<_, _>>();
        print_json("summary", map)?;
    } else {
        println!("field\tvalue");
        for (field, value) in rows {
            if !matches!(value, SummaryCell::JsonOnly(_)) {
                println!("{field}\t{}", value.tsv());
            }
        }
    }
    Ok(())
}

/// The category of values that do not exist for their entity; they count
/// against no row status.
const UNDEFINED_CATEGORY: &str = "undefined";

/// Rows per level, unavailable values per category, and the pass work of
/// a measure report. `measure_unavailable` counts the values that leave a
/// row less than measured; values of the `undefined` category count in
/// `measure_undefined`.
fn push_measure_summary(rows: &mut Vec<(String, SummaryCell)>, measure: &MeasureProbe) {
    for (level, count) in [
        ("bodies", measure.bodies.len()),
        ("faces", measure.faces.len()),
        ("edges", measure.edges.len()),
        ("surfaces", measure.surfaces.len()),
    ] {
        rows.push((format!("measure_{level}"), count.to_string().into()));
    }
    let Some(document) = &measure.document else {
        return;
    };
    let mut undefined = 0_u64;
    let mut per_category: Vec<(&String, u64)> = Vec::new();
    for (category, codes) in &document.unavailable {
        let count = codes.values().sum::<u64>();
        if category.as_str() == UNDEFINED_CATEGORY {
            undefined += count;
        } else {
            per_category.push((category, count));
        }
    }
    rows.push((
        "measure_unavailable".to_owned(),
        per_category
            .iter()
            .map(|(_, count)| count)
            .sum::<u64>()
            .to_string()
            .into(),
    ));
    for (category, count) in per_category {
        rows.push((
            format!("measure_unavailable.{}", cell(category)),
            count.to_string().into(),
        ));
    }
    rows.push(("measure_undefined".to_owned(), undefined.to_string().into()));
    if let Some(work) = &document.work {
        if let (Some(used), Some(allowance)) = (work.used, work.allowance) {
            rows.push((
                "measure_work".to_owned(),
                format!("{used} of {allowance}").into(),
            ));
        }
        if let Some(exhausted) = work.exhausted {
            rows.push((
                "measure_work_exhausted".to_owned(),
                exhausted.to_string().into(),
            ));
        }
    }
}

/// Decode identity, transfer, coverage, and loss rows. `dialects` is false when
/// the source rows already name the same dialect layers.
fn push_decode_summary(
    rows: &mut Vec<(String, SummaryCell)>,
    decode: &DecodeReportProbe,
    dialects: bool,
) -> Result<()> {
    if let Some(format) = decode.identity.format() {
        rows.push(("decode_format".to_owned(), cell(format).into()));
    }
    if let Some(transfer) = decode
        .transfer
        .as_ref()
        .and_then(|state| state.kind.as_ref())
    {
        rows.push(("decode_transfer".to_owned(), cell(transfer).into()));
    }
    if let Some(geometry) = decode
        .transfer
        .as_ref()
        .and_then(|state| state.geometry_transferred)
    {
        rows.push((
            "geometry_transferred".to_owned(),
            geometry.to_string().into(),
        ));
    }
    rows.push((
        "coverage_rows".to_owned(),
        decode.coverage.len().to_string().into(),
    ));
    rows.push((
        "decode_losses".to_owned(),
        decode.losses.len().to_string().into(),
    ));
    if dialects {
        push_dialect_layers_summary(rows, "decode", decode.identity.dialects.as_ref())?;
    }
    Ok(())
}

struct DialectLayersOutput<'a>(&'a DialectLayers);

impl Serialize for DialectLayersOutput<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("DialectLayers", 2)?;
        state.serialize_field("primary", &DialectMatchOutput(self.0.primary()))?;
        let extra = self
            .0
            .iter()
            .skip(1)
            .map(DialectMatchOutput)
            .collect::<Vec<_>>();
        state.serialize_field("extra", &extra)?;
        state.end()
    }
}

struct DialectMatchOutput<'a>(&'a DialectMatch);

impl Serialize for DialectMatchOutput<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let matched = self.0;
        let mut state = serializer.serialize_struct("DialectMatch", 5)?;
        state.serialize_field("format", matched.format())?;
        state.serialize_field("dialect", matched.dialect())?;
        if !matched.declared().is_empty() {
            state.serialize_field("declared", matched.declared())?;
        }
        let admission = admission_value(matched);
        state.serialize_field("admission", &admission)?;
        if let Some(instance) = matched.instance() {
            state.serialize_field("instance", instance)?;
        }
        state.end()
    }
}

fn admission_value(matched: &DialectMatch) -> Value {
    match matched.admission() {
        Admission::Admitted => cadmpeg_core::json!("admitted"),
        Admission::Unverified { using } => cadmpeg_core::json!({
            "unverified": {
                "using": matched.grammar_id(using)
            }
        }),
        Admission::Residual => cadmpeg_core::json!("residual"),
        Admission::Refused => cadmpeg_core::json!("refused"),
    }
}

fn push_dialect_layers_summary(
    rows: &mut Vec<(String, SummaryCell)>,
    prefix: &str,
    layers: Option<&DialectLayers>,
) -> Result<()> {
    let Some(layers) = layers else {
        rows.push((
            format!("{prefix}_dialects"),
            SummaryCell::JsonOnly(serde_json::value::to_raw_value(&())?),
        ));
        return push_dialect_summary(rows, prefix, None);
    };
    rows.push((
        format!("{prefix}_dialect_layers"),
        layers.iter().count().to_string().into(),
    ));
    rows.push((
        format!("{prefix}_dialects"),
        SummaryCell::JsonOnly(serde_json::value::to_raw_value(&DialectLayersOutput(
            layers,
        ))?),
    ));
    push_dialect_summary(rows, prefix, Some(layers.primary()))?;
    let extra: Vec<&str> = layers
        .iter()
        .skip(1)
        .map(|layer| layer.dialect().as_str())
        .collect();
    if !extra.is_empty() {
        rows.push((
            format!("{prefix}_dialect_extra"),
            cell(&extra.join(",")).into(),
        ));
    }
    Ok(())
}

fn push_dialect_summary(
    rows: &mut Vec<(String, SummaryCell)>,
    prefix: &str,
    matched: Option<&DialectMatch>,
) -> Result<()> {
    let Some(matched) = matched else {
        rows.push((format!("{prefix}_dialect"), "null".to_owned().into()));
        return Ok(());
    };
    rows.push((
        format!("{prefix}_dialect_format"),
        cell(matched.format()).into(),
    ));
    rows.push((
        format!("{prefix}_dialect"),
        cell(matched.dialect().as_str()).into(),
    ));
    let admission = admission_value(matched);
    let admission = admission
        .as_str()
        .map_or_else(|| admission.to_string(), cell);
    rows.push((format!("{prefix}_dialect_admission"), admission.into()));
    if let Some(instance) = matched.instance() {
        rows.push((format!("{prefix}_dialect_instance"), cell(instance).into()));
    }
    if !matched.declared().is_empty() {
        rows.push((
            format!("{prefix}_dialect_declared"),
            serde_json::value::to_raw_value(matched.declared())?.into(),
        ));
    }
    Ok(())
}

fn count_severity(findings: &[FindingProbe], severities: &[&str]) -> usize {
    findings
        .iter()
        .filter(|finding| {
            finding
                .severity
                .as_deref()
                .is_some_and(|severity| severities.contains(&severity))
        })
        .count()
}

fn coverage(artifact: &Artifact, json_output: bool) -> Result<()> {
    note_unvalidated_sidecar_fidelity(artifact);
    let decode = match artifact {
        Artifact::Report(report) => report.decode_report.as_ref(),
        Artifact::Sidecar(sidecar) => sidecar.report.as_ref(),
        Artifact::Cadir(_) => bail!(
            "a CADIR document has no decode report; coverage is in the report \
             written by `dump --report` or in the `.fidelity.json` sidecar"
        ),
    };
    let (coverage, note): (&BTreeMap<String, u64>, Option<&str>) = match decode {
        Some(decode) if decode.coverage.is_empty() => {
            (&decode.coverage, Some("(coverage is empty)"))
        }
        Some(decode) => (&decode.coverage, None),
        None => {
            static EMPTY: BTreeMap<String, u64> = BTreeMap::new();
            (
                &EMPTY,
                Some("(no decode report — this command did not decode)"),
            )
        }
    };
    if json_output {
        print_json("coverage", counts_json(coverage))?;
    } else {
        println!("measure\tcount");
        for (measure, count) in coverage {
            println!("{}\t{count}", cell(measure));
        }
    }
    if let Some(note) = note {
        eprintln!("{note}");
    }
    Ok(())
}

fn findings(artifact: &Artifact, json_output: bool) -> Result<()> {
    let report = match artifact {
        Artifact::Report(report) => report,
        Artifact::Cadir(_) => bail!(
            "a CADIR document has no findings; run: cadmpeg check FILE --report report.json \
             && cadmpeg query findings report.json"
        ),
        Artifact::Sidecar(_) => bail!(
            "a decode sidecar has no check findings; run: cadmpeg check FILE \
             --report report.json && cadmpeg query findings report.json \
             (a sidecar carries `coverage` and `losses`)"
        ),
    };
    let (rows, note): (&[FindingProbe], Option<&str>) = match &report.check_report {
        Some(validation) => (&validation.findings, None),
        None => (&[], Some("(no check report; this command did not check)")),
    };
    if json_output {
        let payload = rows
            .iter()
            .enumerate()
            .map(|(index, finding)| {
                cadmpeg_core::json!({
                    "index": index,
                    "check": finding.check,
                    "rule": finding.rule,
                    "severity": finding.severity,
                    "message": finding.message,
                    "entity": finding.entity,
                })
            })
            .collect();
        print_json("findings", serde_json::Value::Array(payload))?;
    } else {
        println!("index\tseverity\tcheck\trule\tentity\tmessage");
        for (index, finding) in rows.iter().enumerate() {
            println!(
                "{index}\t{}\t{}\t{}\t{}\t{}",
                opt(finding.severity.as_ref()),
                opt(finding.check.as_ref()),
                opt(finding.rule.as_ref()),
                opt(finding.entity.as_ref()),
                opt(finding.message.as_ref()),
            );
        }
    }
    if let Some(note) = note {
        eprintln!("{note}");
    }
    Ok(())
}

fn losses(artifact: &Artifact, json_output: bool) -> Result<()> {
    note_unvalidated_sidecar_fidelity(artifact);
    let mut rows: Vec<&LossProbe> = Vec::new();
    let note = match artifact {
        Artifact::Report(report) => {
            let mut has_stage = false;
            for (decode, read, stale) in std::iter::once((
                &report.decode_report,
                &report.read_report,
                &report.sidecar_stale,
            ))
            .chain(report.inputs.iter().map(|input| {
                (
                    &input.decode_report,
                    &input.read_report,
                    &input.sidecar_stale,
                )
            })) {
                for section in [decode, read].into_iter().flatten() {
                    rows.extend(&section.losses);
                    has_stage = true;
                }
                if let Some(loss) = stale {
                    if ![decode, read]
                        .into_iter()
                        .flatten()
                        .any(|section| section.losses.contains(loss))
                    {
                        rows.push(loss);
                    }
                    has_stage = true;
                }
            }
            if let Some(summary) = &report.summary {
                rows.extend(&summary.losses);
                has_stage = true;
            }
            if let Some(export) = &report.export {
                rows.extend(&export.losses);
                has_stage = true;
            }
            if has_stage {
                None
            } else if report.measure.is_some() {
                Some("(this measure report has no decode stage; `query summary` counts its unavailable values)")
            } else {
                Some("(this report has no inspect, decode, check, or export stage)")
            }
        }
        Artifact::Sidecar(sidecar) => match &sidecar.report {
            Some(decode) => {
                rows.extend(&decode.losses);
                None
            }
            None => Some("(this sidecar has no decode report)"),
        },
        Artifact::Cadir(_) => bail!(
            "a CADIR document has no loss notes; losses are in the report written \
             by `--report` or in the `.fidelity.json` sidecar"
        ),
    };
    if json_output {
        let payload = rows
            .iter()
            .map(|loss| {
                let mut row = cadmpeg_core::json!({
                    "code": loss.code.as_ref().map(LossCodeProbe::display),
                    "severity": loss.severity,
                    "message": loss.message,
                });
                if let Some(count) = loss.count {
                    row["count"] = count.into();
                }
                row
            })
            .collect();
        print_json("losses", serde_json::Value::Array(payload))?;
    } else {
        println!("severity\tcode\tcount\tmessage");
        for loss in rows {
            println!(
                "{}\t{}\t{}\t{}",
                opt(loss.severity.as_ref()),
                loss.code
                    .as_ref()
                    .map(|code| cell(&code.display()))
                    .unwrap_or_default(),
                loss.count
                    .map_or_else(String::new, |count| count.to_string()),
                opt(loss.message.as_ref()),
            );
        }
    }
    if let Some(note) = note {
        eprintln!("{note}");
    }
    Ok(())
}

fn note_unvalidated_sidecar_fidelity(artifact: &Artifact) {
    if matches!(artifact, Artifact::Sidecar(_)) {
        eprintln!(
            "(sidecar fidelity validation: not run; `cadmpeg query fidelity FILE` validates it)"
        );
    }
}

fn probe_rows(cadir: &CadirProbe) -> Vec<(String, String, u64)> {
    let mut rows: Vec<(String, String, u64)> = cadir
        .homes()
        .into_iter()
        .flat_map(|(home, arenas)| {
            arenas
                .iter()
                .map(move |(arena, len)| (home.to_owned(), arena.clone(), len.0))
        })
        .collect();
    for (namespace, arenas) in &cadir.native {
        for (arena, len) in arenas {
            rows.push((format!("native.{namespace}"), arena.clone(), len.0));
        }
    }
    rows
}

fn print_count_rows(rows: &[(String, String, u64)], json_output: bool) -> Result<()> {
    if json_output {
        let mut map = serde_json::Map::new();
        for (namespace, arena, entries) in rows {
            map.insert(format!("{namespace}.{arena}"), cadmpeg_core::json!(entries));
        }
        print_json("counts", serde_json::Value::Object(map))?;
    } else {
        println!("namespace\tarena\tentries");
        for (namespace, arena, entries) in rows {
            println!("{}\t{}\t{entries}", cell(namespace), cell(arena));
        }
    }
    Ok(())
}

fn counts(artifact: &Artifact, json_output: bool) -> Result<()> {
    match artifact {
        Artifact::Cadir(cadir) => print_count_rows(&probe_rows(cadir), json_output),
        Artifact::Report(report) => {
            let (entity_counts, note): (&BTreeMap<String, u64>, Option<&str>) =
                match &report.check_report {
                    Some(validation) => (&validation.entity_counts, None),
                    None => {
                        static EMPTY: BTreeMap<String, u64> = BTreeMap::new();
                        (
                            &EMPTY,
                            Some("(no check report; this command did not check)"),
                        )
                    }
                };
            if json_output {
                print_json("counts", counts_json(entity_counts))?;
            } else {
                println!("namespace\tarena\tentries");
                for (arena, entries) in entity_counts {
                    let (home, key) = cadmpeg_ir::ArenaName::parse(arena)
                        .map_or(("model", arena.as_str()), |name| {
                            (name.home().as_str(), name.key())
                        });
                    println!("{home}\t{}\t{entries}", cell(key));
                }
            }
            if let Some(note) = note {
                eprintln!("{note}");
            }
            Ok(())
        }
        Artifact::Sidecar(_) => bail!(
            "a decode sidecar has no entity counts; use `cadmpeg query coverage` or \
             `cadmpeg query losses` on it, or run `cadmpeg check` for entity counts"
        ),
    }
}
