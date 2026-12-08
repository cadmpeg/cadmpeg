// SPDX-License-Identifier: Apache-2.0
//! Shared neutral, fidelity, native, and measurement validators.
use crate::InputCatalog;
use cadmpeg_core::{
    decode::{DecodeArena, DecodeContext},
    CodecError,
};
use cadmpeg_ir::validate::{
    validate_neutral_for_decode, validate_neutral_with_source_fidelity_for_decode,
};
use cadmpeg_ir::{
    report::check::{Finding, ValidationReport},
    CadIr, SourceFidelity,
};
use cadmpeg_measure::{MeasureOptions, WorkProfile};

/// The geometry measurement findings a check adds to its report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryFindings {
    /// Every measurement finding: ring and pcurve order, orientation,
    /// closure, and the declared-measure comparisons.
    All,
    /// Only the declared-measure comparisons, the measurement findings that
    /// can be errors. The others are warnings or information.
    Declared,
}

impl GeometryFindings {
    /// Whether the check measures `document` at all.
    fn measures(self, document: &CadIr) -> bool {
        match self {
            Self::All => {
                !document.geometry.faces.is_empty() || !document.geometry.bodies.is_empty()
            }
            Self::Declared => !document.model.declared_measures.is_empty(),
        }
    }

    /// The findings of one measurement pass over `document` in `ctx`.
    fn run(
        self,
        ctx: &DecodeContext<'_>,
        document: &CadIr,
        options: MeasureOptions,
    ) -> Result<Vec<Finding>, CodecError> {
        match self {
            Self::All => cadmpeg_measure::check_findings(ctx, document, options),
            Self::Declared => cadmpeg_measure::declared_findings(ctx, document, options),
        }
    }
}

/// Compose every validator used by document checks under the caller's session.
/// `geometry` selects the measurement findings the report holds.
pub fn check_with_context(
    ctx: &DecodeContext<'_>,
    inputs: &InputCatalog,
    document: &CadIr,
    source: Option<&SourceFidelity>,
    work: WorkProfile,
    geometry: GeometryFindings,
) -> Result<ValidationReport, CodecError> {
    let options = MeasureOptions {
        work,
        ..MeasureOptions::default()
    };
    let has_native = inputs
        .descriptors()
        .filter_map(|descriptor| descriptor.codec())
        .any(|codec| document.native.namespace(codec.id().as_str()).is_some());
    let has_measure = geometry.measures(document);
    let run_parallel = has_native || has_measure;
    if !run_parallel {
        let mut report = match source {
            Some(source) => validate_neutral_with_source_fidelity_for_decode(ctx, document, source),
            None => validate_neutral_for_decode(ctx, document),
        }?;
        report
            .findings
            .extend(validate_native(ctx, inputs, document, source)?);
        report
            .findings
            .extend(geometry.run(ctx, document, options)?);
        return Ok(report);
    }

    let checkpoint = ctx.checkpoint();
    let (neutral_outcome, native_outcome, measure_outcome) = std::thread::scope(|scope| {
        let neutral_handle = {
            let cp = checkpoint.clone();
            scope.spawn(move || {
                let arena = DecodeArena::new();
                let local_ctx = cp.resume(&arena);
                let res = match source {
                    Some(source) => validate_neutral_with_source_fidelity_for_decode(
                        &local_ctx, document, source,
                    ),
                    None => validate_neutral_for_decode(&local_ctx, document),
                };
                (res, local_ctx.take_trace())
            })
        };
        let measure_handle = has_measure.then(|| {
            let cp = checkpoint.clone();
            let options = options.clone();
            scope.spawn(move || {
                let arena = DecodeArena::new();
                let local_ctx = cp.resume(&arena);
                let res = geometry.run(&local_ctx, document, options);
                (res, local_ctx.take_trace())
            })
        });
        let native = has_native.then(|| {
            let arena = DecodeArena::new();
            let local_ctx = checkpoint.resume(&arena);
            let res = validate_native(&local_ctx, inputs, document, source);
            (res, local_ctx.take_trace())
        });
        let neutral = neutral_handle.join().ok();
        let measure = measure_handle.map(|handle| handle.join().ok());
        (neutral, native, measure)
    });

    let mut report = match neutral_outcome {
        Some((Ok(report), trace)) if ctx.accept_trace(&trace) => report,
        _ => match source {
            Some(source) => {
                validate_neutral_with_source_fidelity_for_decode(ctx, document, source)?
            }
            None => validate_neutral_for_decode(ctx, document)?,
        },
    };
    match native_outcome {
        Some((Ok(findings), trace)) if ctx.accept_trace(&trace) => {
            report.findings.extend(findings);
        }
        Some(_) => {
            report
                .findings
                .extend(validate_native(ctx, inputs, document, source)?);
        }
        None => {}
    }
    match measure_outcome {
        Some(Some((Ok(findings), trace))) if ctx.accept_trace(&trace) => {
            report.findings.extend(findings);
        }
        Some(_) | None => {
            report
                .findings
                .extend(geometry.run(ctx, document, options)?);
        }
    }
    Ok(report)
}

/// Run the validator for each registered native namespace present in the document.
pub fn validate_native(
    ctx: &DecodeContext<'_>,
    inputs: &InputCatalog,
    document: &CadIr,
    source: Option<&SourceFidelity>,
) -> Result<Vec<Finding>, CodecError> {
    let mut findings = Vec::new();
    for descriptor in inputs.descriptors() {
        let Some(codec) = descriptor.codec() else {
            continue;
        };
        if document.native.namespace(codec.id().as_str()).is_some() {
            findings.extend(codec.validate_native(ctx, document, source)?);
        }
    }
    Ok(findings)
}
