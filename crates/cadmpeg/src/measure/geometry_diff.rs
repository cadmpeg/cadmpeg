// SPDX-License-Identifier: Apache-2.0
//! `diff --geometry`: ID-free comparison of two models' measured bodies.
//!
//! Each document is measured at body level in model space under its own
//! session, and `cadmpeg_measure::compare` matches the bodies by geometry.
//! Text output is for people; the TSV prints one row per compared value.

use std::io::{self, Write};
use std::path::Path;

use cadmpeg_core::CodecError;
use cadmpeg_ir::report::decode::DecodeReport;
use cadmpeg_ir::report::loss::LossTaxonomy;
use cadmpeg_ir::DecodeOptions;
use cadmpeg_measure::compare::{
    compare, CompareOptions, Comparison, Operand, Pairing, Row, Verdict,
};
use cadmpeg_measure::reason::CompareCause;
use cadmpeg_measure::report::MeasureReport;
use cadmpeg_measure::{Selection, WorkProfile};
use serde::Serialize;

use super::render::name;
use super::{input_summary, require_geometry, run, MeasureBody, Session};
use crate::application::document::LoadedDocument;
use crate::application::refusal::{ApplicationError, RefusalStage};
use crate::digits::number;

/// How the geometry comparison runs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GeometryArgs {
    pub(crate) compare: CompareOptions,
    pub(crate) profile: WorkProfile,
    /// Print the comparison table instead of text.
    pub(crate) tsv: bool,
}

/// Both documents measured and compared.
pub(crate) struct GeometryDiff {
    a: MeasureReport,
    b: MeasureReport,
    comparison: Comparison,
    surface_diagnostics: Vec<super::surface_diff::SurfaceDiagnostic>,
}

/// The `geometry` member of a `diff` report.
#[derive(Serialize)]
pub(crate) struct GeometryBody<'a> {
    a: MeasureBody<'a>,
    b: MeasureBody<'a>,
    comparison: &'a Comparison,
    #[serde(skip_serializing_if = "empty_diagnostics")]
    surface_diagnostics: &'a [super::surface_diff::SurfaceDiagnostic],
}

fn empty_diagnostics(items: &&[super::surface_diff::SurfaceDiagnostic]) -> bool {
    items.is_empty()
}

/// The TSV header of the comparison table.
const HEADER: [&str; 10] = [
    "a",
    "b",
    "quantity",
    "unit",
    "value_a",
    "value_b",
    "difference",
    "tolerance",
    "rule",
    "agrees",
];

impl GeometryDiff {
    /// Measure the bodies of both documents and compare them.
    pub(crate) fn measure(
        left: &LoadedDocument,
        right: &LoadedDocument,
        options: &DecodeOptions,
        args: &GeometryArgs,
        paths: [&Path; 2],
    ) -> Result<Self, ApplicationError> {
        let session = Session {
            options,
            profile: args.profile,
            density: None,
            reject_empty: false,
        };
        let measured =
            |loaded: &LoadedDocument, path: &Path| -> Result<MeasureReport, ApplicationError> {
                require_geometry(loaded, path)?;
                let transferred = loaded
                    .decode_report()
                    .is_none_or(DecodeReport::geometry_transferred);
                run(session, loaded, &Selection::default(), transferred)
            };
        let a = measured(left, paths[0])?;
        let b = measured(right, paths[1])?;
        let mut comparison = compare(
            &left.ir,
            &a,
            &right.ir,
            &b,
            &args.compare.with_work(args.profile),
        )
        .map_err(|limit| {
            ApplicationError::from(CodecError::ResourceLimit(limit)).at_stage(RefusalStage::Measure)
        })?;
        if [left, right].into_iter().any(|loaded| {
            loaded.decode_report().is_some_and(|report| {
                !report.geometry_transferred()
                    || report.losses.iter().any(|loss| {
                        matches!(
                            loss.code.taxonomy(),
                            LossTaxonomy::GeometryNotTransferred
                                | LossTaxonomy::TopologyNotTransferred
                                | LossTaxonomy::MissingGeometryStream
                                | LossTaxonomy::SourceTopologyInvalid
                                | LossTaxonomy::AssemblyComponentsExternal
                                | LossTaxonomy::AssemblyPlacementsNotTransferred
                        )
                    })
            })
        }) {
            comparison.add_inconclusive_cause(CompareCause::IncompleteDecode);
        }
        let surface_diagnostics = super::surface_diff::compare_surfaces(
            left,
            right,
            &a,
            &b,
            &args.compare,
            &mut comparison,
        );
        Ok(Self {
            a,
            b,
            comparison,
            surface_diagnostics,
        })
    }

    /// The comparison verdict.
    pub(crate) const fn verdict(&self) -> Verdict {
        self.comparison.verdict()
    }

    /// The JSON body: both measure bodies and the comparison.
    pub(crate) fn body<'a>(
        &'a self,
        left: &'a LoadedDocument,
        right: &'a LoadedDocument,
    ) -> GeometryBody<'a> {
        GeometryBody {
            a: MeasureBody {
                input: input_summary(left),
                state: None,
                report: &self.a,
                mesh: None,
            },
            b: MeasureBody {
                input: input_summary(right),
                state: None,
                report: &self.b,
                mesh: None,
            },
            comparison: &self.comparison,
            surface_diagnostics: &self.surface_diagnostics,
        }
    }

    /// Write the comparison to standard output. The last text line starts
    /// with `label`: `verdict`, or `geometry verdict` beside a design
    /// comparison.
    pub(crate) fn print(
        &self,
        args: &GeometryArgs,
        paths: [&Path; 2],
        label: &str,
    ) -> io::Result<()> {
        let mut stdout = io::stdout().lock();
        if args.tsv {
            let mut out = io::BufWriter::new(stdout);
            self.tsv(&mut out)?;
            out.flush()
        } else {
            self.text(&mut stdout, paths, label)
        }
    }

    /// Human-readable blocks: inputs, pairs, unpaired bodies, document rows
    /// and the verdict.
    fn text(&self, out: &mut impl Write, paths: [&Path; 2], label: &str) -> io::Result<()> {
        let comparison = &self.comparison;
        let count = |report: &MeasureReport| match report.bodies().len() {
            1 => "1 body".to_owned(),
            count => format!("{count} bodies"),
        };
        writeln!(
            out,
            "geometry diff {} ({}) vs {} ({})",
            paths[0].display(),
            count(&self.a),
            paths[1].display(),
            count(&self.b)
        )?;
        let placement = comparison.placement();
        writeln!(
            out,
            "  placement     {} / {}",
            name(&placement.a()),
            name(&placement.b())
        )?;
        for pair in comparison.pairs() {
            let marker = match pair.pairing() {
                Pairing::Compatible => "",
                Pairing::Signature => " (signature)",
            };
            writeln!(out, "  pair {} = {}{marker}", pair.a(), pair.b())?;
            for row in pair.quantities() {
                writeln!(out, "    {}", row_text(row))?;
            }
            for diagnostic in self
                .surface_diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.a == pair.a() && diagnostic.b == pair.b())
            {
                writeln!(
                    out,
                    "    surface {} {} face {} {}: {}",
                    diagnostic.side,
                    if diagnostic.side == "a" {
                        &diagnostic.a
                    } else {
                        &diagnostic.b
                    },
                    diagnostic.face,
                    diagnostic.status,
                    diagnostic.reason,
                )?;
            }
        }
        for (label, ids) in [
            ("unmatched a", comparison.unmatched_a()),
            ("unmatched b", comparison.unmatched_b()),
            ("unmeasured a", comparison.unmeasured_a()),
            ("unmeasured b", comparison.unmeasured_b()),
        ] {
            for id in ids {
                writeln!(out, "  {label:<13} {id}")?;
            }
        }
        for class in comparison.ambiguous() {
            writeln!(
                out,
                "  ambiguous     a: {}; b: {}",
                class.a().join(", "),
                class.b().join(", ")
            )?;
        }
        writeln!(out, "  document")?;
        for row in comparison.document() {
            writeln!(out, "    {}", row_text(row))?;
        }
        let causes: Vec<&str> = comparison
            .inconclusive_causes()
            .iter()
            .map(|cause| cause.code())
            .collect();
        if causes.is_empty() {
            writeln!(out, "{label}: {}", name(&comparison.verdict()))
        } else {
            writeln!(
                out,
                "{label}: {} ({})",
                name(&comparison.verdict()),
                causes.join(", ")
            )
        }
    }

    /// The comparison table: one row per compared value, document rows with
    /// `document` in both ID cells, signature pairs, unmatched and ambiguous
    /// bodies.
    fn tsv(&self, out: &mut impl Write) -> io::Result<()> {
        let comparison = &self.comparison;
        writeln!(out, "{}", HEADER.join("\t"))?;
        for pair in comparison.pairs() {
            for row in pair.quantities() {
                writeln!(out, "{}", row_cells(pair.a(), pair.b(), row).join("\t"))?;
            }
        }
        for row in comparison.document() {
            writeln!(out, "{}", row_cells("document", "document", row).join("\t"))?;
        }
        let padding = "\t".repeat(HEADER.len() - 3);
        let mut marker =
            |a: &str, b: &str, quantity: &str| writeln!(out, "{a}\t{b}\t{quantity}{padding}");
        for pair in comparison.pairs() {
            if pair.pairing() == Pairing::Signature {
                marker(pair.a(), pair.b(), "signature_pair")?;
            }
        }
        for id in comparison.unmatched_a() {
            marker(id, "", "unmatched")?;
        }
        for id in comparison.unmatched_b() {
            marker("", id, "unmatched")?;
        }
        for id in comparison.unmeasured_a() {
            marker(id, "", "unmeasured")?;
        }
        for id in comparison.unmeasured_b() {
            marker("", id, "unmeasured")?;
        }
        for class in comparison.ambiguous() {
            for id in class.a() {
                marker(id, "", "ambiguous")?;
            }
            for id in class.b() {
                marker("", id, "ambiguous")?;
            }
        }
        Ok(())
    }
}

/// An operand in full precision.
fn operand(value: Option<&Operand>) -> String {
    match value {
        None => String::new(),
        Some(Operand::Number(value)) => value.to_string(),
        Some(Operand::Flag(flag)) => flag.to_string(),
        Some(Operand::Count(count)) => count.to_string(),
        Some(Operand::Text(text)) => text.clone(),
        Some(Operand::Texts(texts)) => texts.join(","),
    }
}

/// An operand for people.
fn operand_text(value: Option<&Operand>) -> String {
    match value {
        Some(Operand::Number(value)) => number(*value),
        other => operand(other),
    }
}

fn unit_name(row: &Row) -> String {
    row.unit().map_or_else(String::new, |unit| name(&unit))
}

fn row_cells(a: &str, b: &str, row: &Row) -> Vec<String> {
    vec![
        a.to_owned(),
        b.to_owned(),
        row.quantity().to_owned(),
        unit_name(row),
        operand(row.a()),
        operand(row.b()),
        row.difference()
            .map_or_else(String::new, |value| value.to_string()),
        row.tolerance()
            .map_or_else(String::new, |value| value.to_string()),
        name(&row.rule()),
        row.agrees()
            .map_or_else(String::new, |agrees| agrees.to_string()),
    ]
}

fn row_text(row: &Row) -> String {
    let outcome = match (row.agrees(), row.cause()) {
        (Some(true), _) => "agree".to_owned(),
        (Some(false), _) => "disagree".to_owned(),
        (None, Some(cause)) => format!("not compared ({})", cause.code()),
        (None, None) => "informational".to_owned(),
    };
    if row.a().is_none() && row.b().is_none() {
        // A row that compares two sets states its largest difference.
        let largest = match (row.difference(), row.tolerance()) {
            (Some(difference), Some(tolerance)) => {
                format!(
                    "largest {} (tolerance {})",
                    number(difference),
                    number(tolerance)
                )
            }
            (Some(difference), None) => format!("largest {}", number(difference)),
            (None, _) => "counts differ".to_owned(),
        };
        return format!("{:<24} {largest}  {outcome}", row.quantity());
    }
    format!(
        "{:<24} {} = {}  {outcome}",
        row.quantity(),
        operand_text(row.a()),
        operand_text(row.b())
    )
}
