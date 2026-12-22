// SPDX-License-Identifier: Apache-2.0
//! Shared neutral, fidelity, native, and measurement validators.
use crate::InputCatalog;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::{decode::DecodeContext, CodecError};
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
    let mut skipped_native = BTreeSet::new();
    let mut has_native = false;
    for codec in inputs
        .descriptors()
        .filter_map(|descriptor| descriptor.codec())
    {
        let id = codec.id().as_str();
        if document.native.namespace_any(id).is_some() {
            if ctx.wants_native(id) {
                has_native = true;
            } else {
                skipped_native.insert(id.to_owned());
            }
        }
    }
    if let Some(source) = &document.source {
        let id = source.format();
        if !ctx.wants_native(id) && document.native.namespace_any(id).is_none() {
            skipped_native.insert(id.to_owned());
        }
    }
    let workers = if has_native || geometry.measures(document) {
        cadmpeg_core::parallelism()
    } else {
        1
    };
    let neutral = |ctx: &DecodeContext<'_>| match source {
        Some(source) => validate_neutral_with_source_fidelity_for_decode(ctx, document, source),
        None => validate_neutral_for_decode(ctx, document),
    };
    let native = |ctx: &DecodeContext<'_>| validate_native(ctx, inputs, document, source);
    let measured = |ctx: &DecodeContext<'_>| geometry.run(ctx, document, options.clone());
    // The codecs are not `Sync`: native validation runs on this thread.
    let remote = [Remote::Neutral, Remote::Geometry];
    let (forked, native_fork) = ctx.fork_each_beside(
        workers,
        &remote,
        |ctx, validator| match validator {
            Remote::Neutral => neutral(ctx).ok(),
            Remote::Geometry => measured(ctx).ok().map(|findings| ValidationReport {
                coverage: cadmpeg_ir::report::check::ValidationCoverage::default(),
                entity_counts: BTreeMap::new(),
                findings,
            }),
        },
        Some(|ctx: &DecodeContext<'_>| native(ctx).ok()),
    );
    let mut forked = forked.into_iter();
    let (neutral_fork, geometry_fork) = (forked.next(), forked.next());
    let mut report = match neutral_fork {
        Some(fork) if ctx.commit_fork(&fork) => fork.value,
        _ => neutral(ctx)?,
    };
    report.coverage.skipped_native = skipped_native;
    report.findings.extend(match native_fork {
        Some(fork) if ctx.commit_fork(&fork) => fork.value,
        _ => native(ctx)?,
    });
    report.findings.extend(match geometry_fork {
        Some(fork) if ctx.commit_fork(&fork) => fork.value.findings,
        _ => measured(ctx)?,
    });
    Ok(report)
}

/// The validators of a document check that run on worker threads.
enum Remote {
    Neutral,
    Geometry,
}

/// Run the validator for each requested, registered namespace present in the document.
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
        let id = codec.id().as_str();
        if ctx.wants_native(id) && document.native.namespace_any(id).is_some() {
            findings.extend(codec.validate_native(ctx, document, source)?);
        }
    }
    Ok(findings)
}
