// SPDX-License-Identifier: Apache-2.0
//! Decode and inspection reports assembled from F3D identity and transfer facts.

use std::collections::BTreeMap;

use cadmpeg_core::dialect::{DialectLayers, DialectMatch, LayerInstance};
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::ContainerSummary;

use crate::container::ContainerScan;
use crate::loss::F3dLossCode;

/// Identity owner of a decoded F3D member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReportScope {
    /// The member is the decoded document and owns its classified layers.
    Standalone,
    /// The containing F3Z archive owns identity and classifies every member.
    ArchiveMember {
        layers: DialectLayers,
        /// The archive delivers design, so the member decodes its design
        /// intent below [`cadmpeg_core::decode::DecodeDepth::Design`] too.
        design: bool,
    },
}

/// Record source body counts independently of geometry transfer.
pub(crate) fn record_body_inventory(
    report: &mut DecodeBody,
    mesh: Option<usize>,
    brep: Option<usize>,
) {
    use cadmpeg_ir::report::decode::CoverageKey;
    if let Some(count) = mesh {
        report
            .coverage
            .record(CoverageKey::new("f3d/source.mesh-bodies"), count);
    }
    if let Some(count) = brep {
        report
            .coverage
            .record(CoverageKey::new("f3d/source.brep-bodies"), count);
    }
}

/// Build a decode body from route-owned losses. Identity is authored once, on
/// the document, by [`classify_document`].
pub(crate) fn build_decode_report(
    scan: &ContainerScan<'_>,
    transfer: cadmpeg_ir::report::decode::DecodeTransfer,
    mut losses: Vec<LossNote>,
) -> Result<DecodeBody, cadmpeg_core::CodecError> {
    header_losses(scan, &mut losses)?;
    Ok({
        let mut body = DecodeBody::new(transfer);
        body.losses = losses;
        body.notes = crate::container::summary_notes(
            scan,
            if transfer.container_only() {
                crate::container::SummaryScope::ContainerOnly
            } else {
                crate::container::SummaryScope::FullDecode
            },
        );
        body
    })
}

/// Classify the document and every kernel carrier without refusing on a layer
/// identity collision. Returns the layer set and any recoverable
/// classification loss.
pub(crate) fn classify_layers(scan: &ContainerScan<'_>) -> (DialectLayers, Vec<LossNote>) {
    let primary = scan.kind.dialect().clone();
    let mut layers = DialectLayers::of(primary);
    let mut losses = Vec::new();
    let mut add_layer = |layer: DialectMatch| {
        if let Err(duplicate) = layers.insert(layer) {
            losses
                .push(F3dLossCode::DialectLayerCollision.note(duplicate.omission("the document")));
        }
    };
    let instance = if scan.breps.len() + crate::container::text_brep_names(scan).count() > 1 {
        LayerInstance::Tagged
    } else {
        LayerInstance::Sole
    };
    for brep in &scan.breps {
        let header = brep.kernel.as_ref().map_or(
            cadmpeg_asm::dialect::KernelHeaderRef::Unknown,
            crate::container::KernelFraming::as_header_ref,
        );
        add_layer(cadmpeg_asm::dialect::classify_layer(
            header, &brep.name, instance,
        ));
    }
    for name in crate::container::text_brep_names(scan) {
        let parsed = match scan.text_breps.get(name) {
            Some(crate::container::TextBrepFraming::Parsed(stream)) => {
                Some((stream.terminator, stream.header.as_kernel_header()))
            }
            _ => None,
        };
        let header = match &parsed {
            Some((family, header)) => cadmpeg_asm::dialect::KernelHeaderRef::Text(*family, header),
            None => cadmpeg_asm::dialect::KernelHeaderRef::Unknown,
        };
        add_layer(cadmpeg_asm::dialect::classify_layer(header, name, instance));
    }
    (layers, losses)
}

/// Constructs the document's source metadata once from route-owned identity.
///
/// A standalone document classifies its own layers and charges classification
/// and dialect losses ahead of route losses. An archive member uses the outer
/// archive layers already classified by the F3Z session.
pub(crate) fn classify_document(
    scan: &ContainerScan<'_>,
    scope: ReportScope,
    attributes: BTreeMap<String, String>,
    body: &mut DecodeBody,
) -> Result<SourceMeta, cadmpeg_core::CodecError> {
    let dialects = match scope {
        ReportScope::Standalone => {
            let (dialects, mut losses) = classify_layers(scan);
            losses.extend(crate::dialect::dialect_losses(&dialects));
            losses.append(&mut body.losses);
            body.losses = losses;
            dialects
        }
        ReportScope::ArchiveMember { layers, .. } => layers,
    };
    Ok(SourceMeta::classified(
        dialects,
        cadmpeg_core::text::named_entries("the f3d document", attributes)?,
    ))
}

/// Build a single-document inspection summary with the same dialect facts that
/// decode projects into losses.
pub(crate) fn build_inspection_summary(
    scan: &ContainerScan<'_>,
) -> Result<ContainerSummary, cadmpeg_core::CodecError> {
    let (layers, mut losses) = classify_layers(scan);
    losses.extend(crate::dialect::dialect_losses(&layers));
    let mut summary = crate::container::summarize(scan, layers);
    header_losses(scan, &mut losses)?;
    summary.losses = losses;
    Ok(summary)
}

/// Preserve per-entry recovery diagnostics on all inspection and decode routes.
pub(crate) fn header_losses(
    scan: &ContainerScan<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), cadmpeg_core::CodecError> {
    losses.extend(
        scan.directory_recovery
            .as_deref()
            .map(|note| crate::loss::F3dLossCode::ContainerDirectoryRecovered.note(note)),
    );
    losses.extend(scan.given_up.iter().map(GivenUpPart::loss));
    for (name, run, stored) in &scan.unindexed_record_runs {
        let retained = stored.checked_sub(run.start).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(
                "F3D unindexed record run exceeds its stored stream",
            )
        })?;
        losses.push(
            crate::loss::F3dLossCode::UnindexedRecordsRetained
                .note(format!(
                    "{name} stores {} record header(s) in {} byte(s) after its last indexed record, restarting at record index {}; they are not decoded and are retained natively.",
                    run.headers,
                    retained,
                    run.first_record_index
                ))
                .with_provenance(cadmpeg_ir::SourceProvenance::in_stream(
                    "f3d",
                    cadmpeg_ir::stream_name!("BulkStream.dat"),
                    cadmpeg_core::decode::u64_from_index(run.start),
                )),
        );
    }
    for diagnostic in &scan.manifest_diagnostics {
        let message = format!(
            "{} is unreadable; manifest selectors retained",
            diagnostic.field
        );
        losses.push(
            crate::loss::F3dLossCode::ManifestMetadataUnresolved
                .note(message)
                .with_provenance(cadmpeg_ir::SourceProvenance::in_stream(
                    "f3d",
                    cadmpeg_ir::stream_name!("Manifest.dat"),
                    cadmpeg_core::decode::u64_from_index(diagnostic.offset),
                )),
        );
    }
    if let crate::container::F3dContainerKind::Document {
        design_asset_folder,
        shadowed_asset_folder: Some(shadowed),
        ..
    } = &scan.kind
    {
        losses.push(
            crate::loss::F3dLossCode::ManifestAssetFolderInferred
                .note(format!(
                    "listed base resolves to {design_asset_folder:?} and {shadowed:?}; \
                     the folder holding Manifest.dat is the asset folder"
                ))
                .with_provenance(cadmpeg_ir::SourceProvenance::in_stream(
                    "f3d",
                    cadmpeg_ir::stream_name!("Manifest.dat"),
                    0,
                )),
        );
    }

    for brep in &scan.breps {
        let Some(header) = brep
            .kernel
            .as_ref()
            .and_then(crate::container::KernelFraming::model_metadata)
        else {
            continue;
        };
        kernel_tolerance_losses(&brep.name, header.linear, header.angular, losses)?;
        for field in header.unreadable_product_fields() {
            let message = format!(
                "BREP {} header {field} is unreadable; independent records retained",
                brep.name
            );
            losses.push(crate::loss::F3dLossCode::KernelHeaderMetadataUnresolved.note(message));
        }
    }
    for name in crate::container::text_brep_names(scan) {
        let Some(crate::container::TextBrepFraming::Parsed(stream)) = scan.text_breps.get(name)
        else {
            continue;
        };
        kernel_tolerance_losses(
            name,
            stream
                .header
                .resabs_cm()
                .map(cadmpeg_ir::scalar::NonNegativeReal::get),
            stream
                .header
                .resnor()
                .map(cadmpeg_ir::scalar::NonNegativeReal::get),
            losses,
        )?;
        for diagnostic in stream.header.diagnostics.iter().chain(&stream.framing) {
            let message = format!(
                "text BREP {name} byte {}: {}; independent records retained",
                diagnostic.error.offset, diagnostic.error.reason
            );
            let stream_name = cadmpeg_ir::StreamName::try_from(name.to_owned())
                .map_err(cadmpeg_core::CodecError::malformed)?;
            losses.push(
                crate::loss::F3dLossCode::TextHeaderNoncanonical
                    .note(message)
                    .with_provenance(cadmpeg_ir::SourceProvenance::in_stream(
                        "f3d",
                        stream_name,
                        cadmpeg_core::decode::u64_from_index(diagnostic.error.offset),
                    )),
            );
        }
    }
    Ok(())
}

/// Interpret only positive finite tolerances in the canonical document units.
fn kernel_tolerance_losses(
    name: &str,
    linear_cm: Option<f64>,
    angular: Option<f64>,
    losses: &mut Vec<LossNote>,
) -> Result<(), cadmpeg_core::CodecError> {
    for (field, value) in [
        ("resabs", linear_cm.map(|value| value * 10.0)),
        ("resnor", angular),
    ] {
        if value.is_some_and(|value| !value.is_finite() || value <= 0.0) {
            let message = format!("BREP {name} header {field} cannot supply a positive finite document tolerance; value left uninterpreted");
            let stream = cadmpeg_ir::StreamName::try_from(name.to_owned())
                .map_err(cadmpeg_core::CodecError::malformed)?;
            losses.push(
                crate::loss::F3dLossCode::KernelHeaderToleranceUnresolved
                    .note(message)
                    .with_provenance(cadmpeg_ir::SourceProvenance::in_stream("f3d", stream, 0)),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::{build_decode_report, classify_document, ReportScope};
    use crate::test_support::zip_fixture::synthetic_f3d;
    use std::collections::BTreeMap;

    #[test]
    fn body_inventory_keeps_unknown_distinct_from_empty() {
        use cadmpeg_ir::report::decode::{Coverage, CoverageKey};

        let mut report = cadmpeg_ir::codec::DecodeBody::new(
            cadmpeg_ir::report::decode::DecodeTransfer::Geometry {
                geometry_transferred: false,
            },
        );
        super::record_body_inventory(&mut report, Some(2), None);
        let expected: Coverage = [(CoverageKey::new("f3d/source.mesh-bodies"), 2)]
            .into_iter()
            .collect();
        assert_eq!(report.coverage, expected);
        super::record_body_inventory(&mut report, None, Some(0));
        let expected: Coverage = [
            (CoverageKey::new("f3d/source.mesh-bodies"), 2),
            (CoverageKey::new("f3d/source.brep-bodies"), 0),
        ]
        .into_iter()
        .collect();
        assert_eq!(report.coverage, expected);
    }

    #[test]
    fn a_shadowed_asset_folder_is_a_loss_that_names_both_folders() {
        let bytes = synthetic_f3d(true);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut scan = crate::container::scan(&ctx, root).unwrap();
        let inferred = |scan: &crate::container::ContainerScan<'_>| {
            build_decode_report(
                scan,
                cadmpeg_ir::report::decode::DecodeTransfer::at(
                    cadmpeg_core::decode::DecodeDepth::Design,
                    true,
                ),
                Vec::new(),
            )
            .unwrap()
            .losses
            .into_iter()
            .filter(|loss| {
                loss.code == crate::loss::F3dLossCode::ManifestAssetFolderInferred.kind()
            })
            .collect::<Vec<_>>()
        };
        assert!(inferred(&scan).is_empty());
        let crate::container::F3dContainerKind::Document {
            shadowed_asset_folder,
            ..
        } = &mut scan.kind
        else {
            panic!("the fixture is one document");
        };
        *shadowed_asset_folder = Some("FusionAssetName".to_owned());
        let losses = inferred(&scan);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert!(
            loss.message.contains(
                "resolves to \"FusionAssetName[Active]\" and \"FusionAssetName\"; the folder"
            ),
            "{}",
            loss.message
        );
    }

    #[test]
    fn decode_report_includes_a_kernel_identity_collision_loss() {
        let bytes = synthetic_f3d(true);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut scan = crate::container::scan(&ctx, root).unwrap();
        scan.breps.push(scan.breps[0].clone());

        let mut report = build_decode_report(
            &scan,
            cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                true,
            ),
            Vec::new(),
        )
        .unwrap();
        let source =
            classify_document(&scan, ReportScope::Standalone, BTreeMap::new(), &mut report)
                .unwrap();
        assert!(source.dialects().is_some());
        assert!(report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::DialectLayerCollision.kind()));
    }
}
