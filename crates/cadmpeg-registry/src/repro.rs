// SPDX-License-Identifier: Apache-2.0
//! Embeddable reproduction API.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use crate::InputCatalog;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::report::{
    check::{Check, Finding},
    Severity,
};
use cadmpeg_ir::repro::{edges, record, retain, rows};
pub use cadmpeg_ir::repro::{
    Bundle, CutOptions, Document, ManifestEntry, NumberBand, Signature, Stage,
};
use cadmpeg_measure::WorkProfile;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

/// Cut a finding with codec-owned native string classification.
pub fn cut(
    document: &Document,
    finding: &Finding,
    options: &CutOptions,
) -> Result<Bundle, cadmpeg_core::CodecError> {
    let Some(selected) = cadmpeg_ir::repro::selection::select(document, finding, options)? else {
        return Ok(Bundle::incomplete(
            document,
            finding,
            options,
            "required closure exceeds the cut resource bound",
        ));
    };
    if finding.entity.is_none() && finding.related.is_empty() {
        return Ok(Bundle::incomplete(
            document,
            finding,
            options,
            "finding requires complete-document context",
        ));
    }
    let document = &selected;
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let bytes = cadmpeg_core::decode::u64_from_index(cadmpeg_ir::repro::projection_size(
        document, options,
    )?);
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, bytes)?;
    let fields = match cadmpeg_ir::native::privacy::collect(100_000, || {
        crate::validate_native(&ctx, &InputCatalog::with_builtins(), document, None)
    }) {
        Ok(fields) => fields,
        Err(error) => {
            if matches!(&error, cadmpeg_core::CodecError::ResourceLimit(_))
                || matches!(&error, cadmpeg_core::CodecError::InvalidInput(message) if message == "native privacy probe limit exceeded")
            {
                return Ok(Bundle::incomplete(
                    document,
                    finding,
                    options,
                    "native closure classification exceeds the cut resource bound",
                ));
            }
            return Err(error);
        }
    };
    if let Err(error) = ctx.finish_session() {
        if matches!(&error, cadmpeg_core::CodecError::ResourceLimit(_)) {
            return Ok(Bundle::incomplete(
                document,
                finding,
                options,
                "native closure validation exceeds the cut resource bound",
            ));
        }
        return Err(error);
    }
    let mut replacements = std::collections::BTreeMap::new();
    for descriptor in InputCatalog::with_builtins().descriptors() {
        if let Some(codec) = descriptor.codec() {
            replacements.extend(codec.repro_redactions(document)?);
        }
    }
    let mut bundle =
        cadmpeg_ir::repro::cut_with_native(document, finding, options, &fields, &replacements)?;
    if bundle.incomplete_reason.is_none()
        && !check(&bundle)
            .iter()
            .any(|finding| bundle.signature.reproduces(finding))
    {
        bundle.incomplete_reason =
            Some("selected finding does not reproduce from retained context".into());
    }
    Ok(bundle)
}

/// Check a fragment with the same composed validators as the CLI.
pub fn check(bundle: &Bundle) -> Vec<Finding> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let result = (|| {
        let size = cadmpeg_ir::repro::projection_size(&bundle.document, &CutOptions::default())?;
        let ctx = DecodeContext::for_loaded_input(
            &arena,
            &policy,
            cadmpeg_core::decode::u64_from_index(size),
        )?;
        let report = crate::check_with_context(
            &ctx,
            &InputCatalog::with_builtins(),
            &bundle.document,
            None,
            WorkProfile::Desktop,
            crate::GeometryFindings::All,
        )?;
        ctx.finish_session()?;
        let mut findings = report.findings;
        if let Some(reason) = &bundle.incomplete_reason {
            findings.push(Finding::new(
                Check::FragmentSkipped,
                cadmpeg_ir::rule_name!("registry/repro.cut-incomplete"),
                Severity::Info,
                format!("cut incomplete: {reason}"),
            ));
        }
        Ok::<_, cadmpeg_core::CodecError>(findings)
    })();
    result.unwrap_or_else(|error| {
        vec![Finding::new(
            Check::MeasurementIncomplete,
            cadmpeg_ir::rule_name!("registry/repro.fragment-validation-stopped"),
            Severity::Blocking,
            format!("fragment validation stopped: {error}"),
        )]
    })
}

/// Reduce rows and their incoming dependents while retaining the signature.
pub fn shrink(
    bundle: &Bundle,
    signature: &Signature,
    budget: Duration,
    cancel: &dyn Fn() -> bool,
) -> Bundle {
    let start = Instant::now();
    let stopped = || start.elapsed() >= budget || cancel();
    let mut best = bundle.clone();
    if stopped() {
        return best;
    }
    if signature.stage != Stage::Check
        || !check(bundle)
            .iter()
            .any(|finding| signature.reproduces(finding))
        || stopped()
    {
        return best;
    }
    let mut width = usize::MAX;
    loop {
        if stopped() {
            break;
        }
        let Ok(value) = cadmpeg_ir::hash::finite_json::to_json_value(&best.document) else {
            break;
        };
        let all = rows(&value);
        if all.is_empty() {
            break;
        }
        let mut dependents = vec![Vec::new(); all.len()];
        for (source, targets) in edges(&value, &all).into_iter().enumerate() {
            for target in targets {
                dependents[target].push(source);
            }
        }
        let mut groups = BTreeMap::new();
        for (index, row) in all.iter().enumerate() {
            if let Some(codec) = row
                .arena
                .strip_prefix("/native/")
                .and_then(|path| path.split('/').next())
            {
                let first = *groups.entry(codec).or_insert(index);
                if first != index {
                    dependents[first].push(index);
                    dependents[index].push(first);
                }
            }
        }
        width = width.min(all.len().div_ceil(2)).max(1_usize);
        let mut improved = false;
        for begin in (0..all.len()).step_by(width) {
            if stopped() {
                return best;
            }
            let end = begin
                .checked_add(width)
                .map_or(all.len(), |end| end.min(all.len()));
            let mut pending: Vec<_> = (begin..end).collect();
            let mut dropped = vec![false; all.len()];
            let Some(fill_end) = begin.checked_add(pending.len()) else {
                return best;
            };
            if let Some(slice) = dropped.get_mut(begin..fill_end) {
                slice.fill(true);
            }
            while let Some(index) = pending.pop() {
                if stopped() {
                    return best;
                }
                for &source in &dependents[index] {
                    if !dropped[source] {
                        dropped[source] = true;
                        pending.push(source);
                    }
                }
            }
            let keep: BTreeSet<usize> = (0..all.len()).filter(|&index| !dropped[index]).collect();
            let mut candidate_value = value.clone();
            retain(&mut candidate_value, &all, &keep);
            let Ok(document) = cadmpeg_ir::CadIr::from_projection(candidate_value) else {
                continue;
            };
            let mut candidate = best.clone();
            candidate.document = document;
            let retained: BTreeSet<_> = keep
                .iter()
                .filter_map(|&index| record(&value, &all[index])["id"].as_str())
                .collect();
            candidate.roots.retain(|id| retained.contains(id.as_str()));
            if stopped() {
                return best;
            }
            let reproduced = check(&candidate)
                .into_iter()
                .find(|finding| signature.reproduces(finding));
            if stopped() {
                return best;
            }
            if let Some(finding) = reproduced {
                candidate.roots = finding.entity.into_iter().chain(finding.related).collect();
                if candidate.refresh_manifest().is_err() {
                    return best;
                }
                best = candidate;
                improved = true;
                break;
            }
        }
        if !improved {
            if width == 1 {
                break;
            }
            width = width.div_ceil(2);
        }
    }
    best
}
