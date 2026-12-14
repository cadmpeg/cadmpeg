// SPDX-License-Identifier: Apache-2.0
//! Input detection and loading into CADIR.

use std::fs::File;
use std::path::Path;

use anyhow::{anyhow, Context};
use cadmpeg_core::decode::{ContentScope, DecodeArena, DecodeContext, View};
use cadmpeg_ir::codec::{Confidence, ContentDigest, DecodeOptions, FormatId};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::{CadIr, DecodeSidecar, ReadFailure, ReadOptions};

use cadmpeg_registry::{
    ForcedInput, InputCatalog, ResolveSourceError, ResolvedSource, Selection, DETECTION_PREFIX_LEN,
};

use crate::application::artifact_store::{self, PayloadSpool, SidecarLoad};
use crate::application::document::{LoadOrigin, LoadedDocument};
use crate::application::refusal::{ApplicationError, ConversionRefusal};

pub(crate) mod companions;

/// Restates a detection failure with the flag that overrides it.
///
/// The registry states the fact; naming `--input-format` is this crate's job,
/// because the flag is this crate's.
pub(crate) fn detection_failure(error: &ResolveSourceError) -> anyhow::Error {
    anyhow!("{error}; pass --input-format")
}

/// The ids of the formats this build reads, comma-separated, for a refusal
/// that names no recognized format. `with_cadir` keeps the CADIR document
/// format in the list.
pub(crate) fn supported_formats(catalog: &InputCatalog, with_cadir: bool) -> String {
    cadmpeg_registry::format_rows(catalog)
        .iter()
        .map(|row| row.id.as_str())
        .filter(|id| with_cadir || *id != "cadir")
        .collect::<Vec<_>>()
        .join(", ")
}

/// Load CADIR from a native CAD file or CADIR JSON.
///
/// A native decode failure is classified into an [`ApplicationError`] here,
/// at the only site that knows the path and the selected codec.
///
/// An explicit input format bypasses detection. Without one, the registered
/// codec with the strongest match decodes the file. An input beginning with a
/// JSON object is parsed as CADIR when no native codec recognizes it.
///
/// Every command loads through here, so here is where the load's notices go
/// to stderr: a decode sidecar the load ignored, each entry of a CADIR read's
/// report, a document whose scope is below full, and a detection below high
/// confidence.
pub(crate) fn load_artifact(
    catalog: &InputCatalog,
    path: &Path,
    options: &DecodeOptions,
    forced: Option<ForcedInput>,
) -> Result<LoadedDocument, ApplicationError> {
    load_artifact_spooled(catalog, path, options, forced, None, DigestReaders::Any)
}

/// Which native decodes of a load record the content digest of their
/// document (§3.1, Rule B).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DigestReaders {
    /// Every decode: a reader of the digest can follow the load.
    Any,
    /// No reader of the document content digest follows the load.
    None,
    /// Only a decode by the codec of this format, whose writer compares the
    /// document with the digest. No other reader follows the load.
    Writer(FormatId),
}

/// [`load_artifact`], with a native decode that leaves the canonical JSON of
/// the document in `spool` ([`LoadedDocument::rendering`]) and records the
/// content digest for `readers`.
pub(crate) fn load_artifact_spooled(
    catalog: &InputCatalog,
    path: &Path,
    options: &DecodeOptions,
    forced: Option<ForcedInput>,
    spool: Option<&PayloadSpool>,
    readers: DigestReaders,
) -> Result<LoadedDocument, ApplicationError> {
    let document = load(catalog, path, options, forced, spool, readers)?;
    print_load_notice(path, &document);
    Ok(document)
}

fn print_load_notice(path: &Path, document: &LoadedDocument) {
    for entry in document
        .read_report
        .iter()
        .flat_map(|report| &report.losses)
    {
        eprintln!(
            "warning: {}: {}",
            cadmpeg_ir::report::strictness::code_name(&entry.code),
            entry.message
        );
    }
    if let Some(note) = scope_note(document.ir.scope()) {
        eprintln!("note: {}: {note}", path.display());
    }
    let LoadOrigin::Decoded {
        selection: Selection::Detected { confidence },
        report,
        ..
    } = &document.origin
    else {
        return;
    };
    if *confidence < Confidence::High {
        let format_id = report.format();
        eprintln!(
            "warning: detected {format_id} with {confidence} confidence; use --input-format to override"
        );
    }
}

/// The note for a document that excludes `model` or `design`. The arenas of
/// an excluded class state nothing about the source. `process` left false
/// beside a held `design` is the ordinary design-depth result (§2.1), not a
/// shortfall of the request.
fn scope_note(scope: ContentScope) -> Option<String> {
    let required = if scope.design {
        ContentScope::design()
    } else {
        ContentScope::full()
    };
    let excluded = scope.missing_from(required);
    (!excluded.is_empty()).then(|| {
        format!(
            "the document's scope excludes {excluded}; the arenas of an excluded class state \
             nothing about the source"
        )
    })
}

fn load(
    catalog: &InputCatalog,
    path: &Path,
    options: &DecodeOptions,
    forced: Option<ForcedInput>,
    spool: Option<&PayloadSpool>,
    readers: DigestReaders,
) -> Result<LoadedDocument, ApplicationError> {
    let companions = companions::Directory::beside(path);
    let arena = DecodeArena::new();
    let ctx =
        DecodeContext::new(&arena, &options.policy, options.demand).with_companions(&companions);
    let ctx = match spool {
        Some(spool) => ctx.with_spool(spool),
        None => ctx,
    };
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut prefix =
        cadmpeg_container::compound::read_detection_prefix(&ctx, &mut file, DETECTION_PREFIX_LEN)
            .map_err(|error| artifact_store::read_error(path, error))?;
    let resolved = catalog
        .resolve_seekable_source(&ctx, View::over_retained(&prefix), &mut file, forced)
        .map_err(|error| match error {
            ResolveSourceError::Codec(error) => {
                ApplicationError::from(artifact_store::read_error(path, error))
            }
            error => ApplicationError::from(detection_failure(&error)),
        })?;
    match resolved {
        ResolvedSource::Native { codec, selection } => {
            let format_id = codec.id();
            ctx.complete_input(&mut file, &mut prefix)
                .map_err(|error| artifact_store::read_error(path, error))?;
            let digest = match readers {
                DigestReaders::None => ContentDigest::Omit,
                DigestReaders::Writer(writer) if writer != format_id => ContentDigest::Omit,
                DigestReaders::Any | DigestReaders::Writer(_) => ContentDigest::Record,
            };
            let result = codec.decode_with_context(
                &ctx,
                View::over_retained(&prefix),
                &options.strictness,
                digest,
            );
            ctx.finish_session()?;
            let result = result.map_err(|failure| {
                ApplicationError::from_decode_failure(path, format_id, failure)
            })?;
            return Ok(LoadedDocument::decoded(
                result,
                selection,
                cadmpeg_core::decode::u64_from_index(prefix.len()),
            ));
        }
        ResolvedSource::Cadir => {}
        ResolvedSource::Unrecognized => {
            return Err(anyhow!(
                "unrecognized format for {}; supported formats: {}; `cadmpeg formats` lists \
                 their extensions; use --input-format to override detection",
                path.display(),
                supported_formats(catalog, true)
            )
            .into());
        }
    }

    let max_bytes = options.policy.limits.max_input_bytes;
    ctx.complete_input(&mut file, &mut prefix)
        .map_err(|error| artifact_store::read_error(path, error))?;
    ctx.finish_session()?;
    // The decode's strictness judges the report of this CADIR read. A restored
    // sidecar's report describes an earlier decode and never decides (CADIR v11
    // §3.5).
    let read_options = ReadOptions {
        limits: options.policy.limits,
        strictness: Strictness::default(),
    };
    let read = CadIr::read(&prefix, &read_options).map_err(|error| match error {
        ReadFailure::ResourceLimit(limit) => {
            ApplicationError::from(cadmpeg_core::CodecError::ResourceLimit(limit))
        }
        ReadFailure::StrictRejected {
            report,
            entry,
            depth,
        } => ConversionRefusal::StrictReadRejected {
            report: cadmpeg_ir::report::decode::DecodeReport::of_cadir_read(report, depth),
            entry,
        }
        .into(),
        _ if names_decode_sidecar(path) => anyhow!(
            "{} is a decode sidecar; pass the CADIR document beside it",
            path.display()
        )
        .into(),
        error => anyhow!(
            "{} is neither a recognized CAD file nor a valid .cadir.json document: {error}",
            path.display()
        )
        .into(),
    })?;
    let input_bytes = cadmpeg_core::decode::u64_from_index(prefix.len());
    let sidecar = artifact_store::load_matching_sidecar(path, &prefix, max_bytes)?;
    let loaded = match sidecar {
        SidecarLoad::Absent => LoadedDocument::read(read, input_bytes, None),
        SidecarLoad::Stale(loss) => LoadedDocument::read(read, input_bytes, Some(loss)),
        SidecarLoad::Matching(sidecar, notes) => {
            let DecodeSidecar {
                report, fidelity, ..
            } = *sidecar;
            let (document, mut read_report, fidelity) = match fidelity {
                Some(fidelity) => read
                    .with_sidecar(fidelity)
                    .map_err(|error| anyhow!("{}: {error}", path.display()))?,
                None => read.without_sidecar(),
            };
            read_report.extend(notes);
            LoadedDocument::restored(document, report, fidelity, input_bytes)
                .with_read_report(read_report)
        }
    };
    let report = loaded
        .read_report
        .as_ref()
        .ok_or_else(|| anyhow!("CADIR read report is absent"))?;
    if let Some(entry) = options.strictness.first_refused(&report.losses, false) {
        return Err(ConversionRefusal::StrictReadRejected {
            report: report.clone(),
            entry,
        }
        .into());
    }
    Ok(loaded)
}

/// Whether the file name has the decode-sidecar suffix that `dump` writes
/// beside a CADIR document.
fn names_decode_sidecar(path: &Path) -> bool {
    path.file_name()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|name| name.ends_with(".fidelity.json"))
}

#[cfg(test)]
#[allow(clippy::default_trait_access)]
mod tests {
    use super::load_artifact;
    use crate::application::document::LoadOrigin;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::codec::DecodeOptions;
    use cadmpeg_ir::CadIr;
    use cadmpeg_ir::{report::decode::DecodeReport, DecodeSidecar, SourceFidelity};
    use cadmpeg_registry::{ForcedInput, InputCatalog};

    #[cfg(feature = "iges")]
    #[test]
    fn a_check_load_omits_the_content_digest_without_changing_findings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("part.igs");
        std::fs::write(
            &path,
            include_bytes!("../tests/fixtures/measure/measure_implicit_outer_plane.igs"),
        )
        .unwrap();
        let catalog = InputCatalog::with_builtins();
        let options = DecodeOptions::default();
        let recorded = load_artifact(&catalog, &path, &options, None).unwrap();
        let omitted = super::load_artifact_spooled(
            &catalog,
            &path,
            &options,
            None,
            None,
            super::DigestReaders::None,
        )
        .unwrap();
        assert_eq!(recorded.ir, omitted.ir);
        assert_eq!(recorded.decode_report(), omitted.decode_report());
        let mut recorded_fidelity = recorded.fidelity().unwrap().clone();
        assert!(recorded_fidelity.content_digest.take().is_some());
        assert_eq!(omitted.fidelity(), Some(&recorded_fidelity));

        let findings = |document| {
            crate::application::validators::validate_loaded(
                &catalog,
                document,
                &options.policy,
                cadmpeg_measure::WorkProfile::Desktop,
                cadmpeg_registry::GeometryFindings::All,
            )
            .unwrap()
        };
        assert_eq!(findings(&recorded), findings(&omitted));
    }

    #[test]
    fn every_sub_full_scope_is_noted() {
        use cadmpeg_core::decode::ContentScope;

        assert_eq!(
            super::scope_note(ContentScope::geometry()).as_deref(),
            Some(
                "the document's scope excludes design, process; the arenas of an excluded class \
                 state nothing about the source"
            )
        );
        assert_eq!(super::scope_note(ContentScope::design()), None);
        assert_eq!(super::scope_note(ContentScope::full()), None);
    }

    #[test]
    fn input_acquisition_resource_refusal_stays_typed() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("input.json");
        std::fs::write(&path, b"12345").expect("input");
        let mut options = DecodeOptions::default();
        options.policy.limits.max_input_bytes = 4;
        let error = load_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &options,
            Some(ForcedInput::Cadir),
        )
        .expect_err("input limit");
        assert!(
            matches!(error.refusal(), Some(crate::application::refusal::ConversionRefusal::ResourceLimit { limit, .. }) if limit.dimension == cadmpeg_core::decode::ResourceDimension::InputBytes && limit.limit == 4)
        );
    }

    #[test]
    fn matching_sidecar_restores_decoded_origin_and_a_stale_one_is_ignored() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("part.cadir.json");
        let text = CadIr::empty().to_canonical_json().unwrap();
        std::fs::write(&path, &text).unwrap();
        let report: DecodeReport = json::from_value(cadmpeg_core::json!({
            "identity": {"kind": "unclassified", "format": "test"},
            "transfer": {"kind": "design", "geometry_transferred": false},
            "coverage": {},
            "losses": [],
            "notes": [],
            "transfer_ledger": {"entries": []},
        }))
        .unwrap();
        let sidecar = DecodeSidecar::bind_sha256(
            cadmpeg_ir::hash::digest::Sha256Digest::digest(text.as_bytes()),
            report,
            SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(b"source")),
        );
        std::fs::write(
            cadmpeg_ir::decode_sidecar_path(&path).unwrap(),
            sidecar.to_canonical_json().unwrap(),
        )
        .unwrap();

        let outcome = load_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &DecodeOptions::default(),
            Some(ForcedInput::Cadir),
        )
        .unwrap();
        assert!(matches!(outcome.origin, LoadOrigin::Restored { .. }));
        assert_eq!(outcome.input_bytes, u64::try_from(text.len()).unwrap());

        std::fs::write(&path, format!("{text}\n")).unwrap();
        let outcome = load_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &DecodeOptions::default(),
            Some(ForcedInput::Cadir),
        )
        .expect("a stale sidecar does not refuse the load");
        assert_eq!(outcome.origin, LoadOrigin::Neutral);
        assert_eq!(outcome.ir, CadIr::empty());
        let loss = outcome
            .stale_sidecar
            .expect("the load reports the stale sidecar");
        assert_eq!(loss.code, cadmpeg_ir::source_fidelity::sidecar_stale_kind());
        assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
    }

    #[test]
    fn newer_report_and_fidelity_are_reported_and_the_report_survives() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("part.cadir.json");
        let text = CadIr::empty().to_canonical_json().unwrap();
        std::fs::write(&path, &text).unwrap();
        let report =
            DecodeReport::of_cadir_read(Vec::new(), cadmpeg_core::decode::DecodeDepth::Design);
        let fidelity =
            SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(b"source"));
        let sidecar = DecodeSidecar::bind_sha256(
            cadmpeg_ir::hash::digest::Sha256Digest::digest(text.as_bytes()),
            report,
            fidelity.clone(),
        );
        let sidecar_path = cadmpeg_ir::decode_sidecar_path(&path).unwrap();
        let mut wire = json::to_value(sidecar).unwrap();
        wire["report"]["future"] = cadmpeg_core::json!(true);
        wire["future"] = cadmpeg_core::json!(true);
        std::fs::write(&sidecar_path, wire.to_string()).unwrap();
        let load = || {
            load_artifact(
                &InputCatalog::with_builtins(),
                &path,
                &DecodeOptions::default(),
                Some(ForcedInput::Cadir),
            )
            .unwrap()
        };
        let loaded = load();
        assert_eq!(loaded.fidelity(), Some(&fidelity));
        let losses = &loaded.read_report.as_ref().unwrap().losses;
        assert!(losses
            .iter()
            .any(|loss| loss.code == cadmpeg_ir::source_fidelity::sidecar_report_unread_kind()));
        assert!(losses
            .iter()
            .any(|loss| loss.code.to_string() == "read/member.ignored"));
        wire["fidelity"]["future"] = cadmpeg_core::json!(true);
        std::fs::write(sidecar_path, wire.to_string()).unwrap();
        let loaded = load();
        assert!(loaded.stale_sidecar.is_none());
        assert!(
            matches!(&loaded.origin, LoadOrigin::Restored { report: cadmpeg_ir::source_fidelity::SidecarReport::Unread(original), .. } if original == wire["report"].as_object().unwrap())
        );
        assert!(loaded
            .read_report
            .as_ref()
            .unwrap()
            .losses
            .iter()
            .any(|loss| loss.code == cadmpeg_ir::source_fidelity::sidecar_fidelity_unread_kind()));
        let mut options = DecodeOptions::default();
        options.strictness.floor = Some(cadmpeg_ir::report::Severity::Warning);
        let error = load_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &options,
            Some(ForcedInput::Cadir),
        )
        .unwrap_err();
        assert!(matches!(
            error.refusal(),
            Some(crate::application::refusal::ConversionRefusal::StrictReadRejected { .. })
        ));
    }
    #[test]
    fn a_record_the_read_gives_up_takes_its_sidecar_annotations() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("part.cadir.json");
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let given_up = ir.geometry.points[0].id.as_str();
        let kept = ir.geometry.points[1].id.as_str();
        let mut value = json::to_value(&ir).unwrap();
        value["geometry"]["points"][0]["position"] = cadmpeg_core::json!("not a point");
        let text = value.to_string();
        std::fs::write(&path, &text).unwrap();
        let report: DecodeReport = json::from_value(cadmpeg_core::json!({
            "identity": {"kind": "unclassified", "format": "test"},
            "transfer": {"kind": "design", "geometry_transferred": false},
            "coverage": {},
            "losses": [],
            "notes": [],
            "transfer_ledger": {"entries": []},
        }))
        .unwrap();
        let stream =
            cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!("test:source"));
        let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
        annotations.note(
            cadmpeg_ir::ids::Identity::new(given_up).expect("identity grammar"),
            &stream,
            0,
            None,
        );
        annotations.note(
            cadmpeg_ir::ids::Identity::new(kept).expect("identity grammar"),
            &stream,
            0,
            None,
        );
        let mut fidelity =
            SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(b"source"));
        fidelity.annotations = annotations.build();
        let sidecar = DecodeSidecar::bind_sha256(
            cadmpeg_ir::hash::digest::Sha256Digest::digest(text.as_bytes()),
            report,
            fidelity,
        );
        std::fs::write(
            cadmpeg_ir::decode_sidecar_path(&path).unwrap(),
            sidecar.to_canonical_json().unwrap(),
        )
        .unwrap();

        let outcome = load_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &DecodeOptions::default(),
            Some(ForcedInput::Cadir),
        )
        .unwrap();
        let LoadOrigin::Restored { fidelity, .. } = outcome.origin else {
            panic!("the matching sidecar is restored: {:?}", outcome.origin);
        };
        let keys: Vec<&str> = fidelity
            .annotations
            .provenance
            .keys()
            .map(cadmpeg_ir::annotations::AnnotationKey::as_str)
            .collect();
        assert_eq!(keys, [kept]);
    }
}
