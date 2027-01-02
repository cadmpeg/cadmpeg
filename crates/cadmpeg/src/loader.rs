// SPDX-License-Identifier: Apache-2.0
//! Input detection and loading into CADIR.

use std::fs::File;
use std::path::Path;

use anyhow::{anyhow, Context};
use cadmpeg_core::decode::{ContentScope, DecodeArena, DecodeContext, View};
use cadmpeg_ir::codec::{Confidence, ContentDigest, DecodeOptions};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::{CadIr, DecodeSidecar, ReadFailure, ReadOptions};

use cadmpeg_registry::{ForcedInput, InputCatalog, ResolveSourceError, ResolvedSource, Selection};

use crate::application::artifact_store::{self, PayloadSpool, SidecarLoad};
use crate::application::document::{Content, LoadedDocument};
use crate::application::refusal::{ApplicationError, ConversionRefusal};

pub(crate) mod companions;
pub(crate) mod components;

pub(crate) fn detection_refusal(path: &Path, error: ResolveSourceError) -> ApplicationError {
    let message = format!("{error}; pass --input-format");
    match error {
        ResolveSourceError::Codec(error) => match error {
            cadmpeg_core::CodecError::Io(error) => ApplicationError::from(
                artifact_store::read_error(path, cadmpeg_core::CodecError::Io(error)),
            ),
            error => ApplicationError::from_detection_codec_failure(path, error),
        },
        ResolveSourceError::Ambiguous(tie) => ConversionRefusal::AmbiguousInput {
            confidence: tie.confidence(),
            candidates: tie.candidates().to_vec(),
            message,
        }
        .into(),
        ResolveSourceError::Unregistered(format) => {
            ConversionRefusal::UnregisteredInputFormat { format, message }.into()
        }
        other => ApplicationError::from(anyhow!("{other}; pass --input-format")),
    }
}

pub(crate) fn unrecognized_input(catalog: &InputCatalog, path: &Path) -> ConversionRefusal {
    ConversionRefusal::UnrecognizedInput {
        message: format!(
            "unrecognized format for {}; supported formats: {}; `cadmpeg formats` lists \
             their extensions; use --input-format to override detection",
            path.display(),
            supported_formats(catalog, true)
        ),
    }
}

pub(crate) fn supported_formats(catalog: &InputCatalog, with_cadir: bool) -> String {
    cadmpeg_registry::format_rows(catalog)
        .iter()
        .map(|row| row.id.as_str())
        .filter(|id| with_cadir || *id != "cadir")
        .collect::<Vec<_>>()
        .join(", ")
}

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
    Any,
    None,
    Writer(FormatId),
}

pub(crate) struct ResolvedFile<'a> {
    pub(crate) file: File,
    pub(crate) prefix: Vec<u8>,
    pub(crate) source: ResolvedSource<'a>,
}

pub(crate) fn load_resolved_artifact(
    catalog: &InputCatalog,
    path: &Path,
    options: &DecodeOptions,
    mut resolved: ResolvedFile<'_>,
) -> Result<LoadedDocument, ApplicationError> {
    use std::io::Seek as _;
    if !matches!(resolved.source, ResolvedSource::Unrecognized) {
        resolved
            .file
            .seek(std::io::SeekFrom::Start(0))
            .with_context(|| format!("rewinding {}", path.display()))?;
        resolved.prefix.clear();
    }
    let companions = companions::Directory::beside(path);
    let arena = DecodeArena::new();
    let ctx =
        DecodeContext::new(&arena, &options.policy, options.demand).with_companions(&companions);
    let document = load_with_resolved(catalog, path, options, ctx, resolved, DigestReaders::Any)?;
    print_load_notice(path, &document);
    Ok(document)
}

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
    if let Some(note) = scope_note(document.ir().scope()) {
        eprintln!("note: {}: {note}", path.display());
    }
    let Content::Decoded {
        selection: Selection::Detected { confidence },
        result,
    } = &document.content
    else {
        return;
    };
    if *confidence < Confidence::High {
        let format_id = result.report().format();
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
    let (prefix, resolved) =
        cadmpeg_registry::read_and_resolve_seekable_source(catalog, &ctx, &mut file, forced)
            .map_err(|error| detection_refusal(path, error))?;
    load_with_resolved(
        catalog,
        path,
        options,
        ctx,
        ResolvedFile {
            file,
            prefix,
            source: resolved,
        },
        readers,
    )
}

fn load_with_resolved(
    catalog: &InputCatalog,
    path: &Path,
    options: &DecodeOptions,
    ctx: DecodeContext<'_>,
    resolved: ResolvedFile<'_>,
    readers: DigestReaders,
) -> Result<LoadedDocument, ApplicationError> {
    let ResolvedFile {
        mut file,
        mut prefix,
        source: resolved,
    } = resolved;
    match resolved {
        ResolvedSource::Native { codec, selection } => {
            let format_id = codec.id();
            ctx.complete_input(&mut file, &mut prefix)
                .map_err(|error| artifact_store::read_error(path, error))?;
            let input_bytes = cadmpeg_core::decode::u64_from_index(prefix.len());
            let source_image: std::sync::Arc<[u8]> = std::sync::Arc::from(prefix);
            let ctx = ctx.with_source_image(std::sync::Arc::clone(&source_image));
            let digest = match readers {
                DigestReaders::None => ContentDigest::Omit,
                DigestReaders::Writer(writer) if writer != format_id => ContentDigest::Omit,
                DigestReaders::Any | DigestReaders::Writer(_) => ContentDigest::Record,
            };
            let result = codec.decode_with_context(
                &ctx,
                View::over_retained(&source_image),
                &options.strictness,
                digest,
            );
            ctx.finish_session()?;
            let result = result.map_err(|failure| {
                ApplicationError::from_decode_failure(path, format_id, failure)
            })?;
            return Ok(LoadedDocument::decoded(result, selection, input_bytes));
        }
        ResolvedSource::Cadir => {}
        ResolvedSource::Unrecognized => {
            let max_bytes = options.policy.limits.max_input_bytes;
            if cadmpeg_core::decode::u64_from_index(prefix.len()) >= max_bytes {
                ctx.complete_input(&mut file, &mut prefix)
                    .map_err(|error| artifact_store::read_error(path, error))?;
            }
            return Err(unrecognized_input(catalog, path).into());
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
        ReadFailure::Io(error) => ApplicationError::from(error),
        _ if names_decode_sidecar(path) => ConversionRefusal::UnrecognizedInput {
            message: format!(
                "{} is a decode sidecar; pass the CADIR document beside it",
                path.display()
            ),
        }
        .into(),
        error => ConversionRefusal::UnrecognizedInput {
            message: format!(
                "{} is neither a recognized CAD file nor a valid .cadir.json document: {error}",
                path.display()
            ),
        }
        .into(),
    })?;
    let input_bytes = cadmpeg_core::decode::u64_from_index(prefix.len());
    let sidecar = artifact_store::load_matching_sidecar(path, &prefix, max_bytes)?;
    let loaded = match sidecar {
        SidecarLoad::Absent => LoadedDocument::read(read, input_bytes, None),
        SidecarLoad::Stale(loss) => LoadedDocument::read(read, input_bytes, Some(*loss)),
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

fn names_decode_sidecar(path: &Path) -> bool {
    path.file_name()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|name| name.ends_with(".fidelity.json"))
}

#[cfg(test)]
#[allow(clippy::default_trait_access)]
mod tests {
    use super::load_artifact;
    use crate::application::document::Content;
    use cadmpeg_ir::codec::DecodeOptions;
    use cadmpeg_ir::CadIr;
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
        assert_eq!(recorded.ir(), omitted.ir());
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
        crate::test_support::write_sidecar(&path, &text, crate::test_support::source_fidelity(&[]));

        let outcome = load_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &DecodeOptions::default(),
            Some(ForcedInput::Cadir),
        )
        .unwrap();
        assert!(matches!(outcome.content, Content::Restored { .. }));
        assert_eq!(outcome.input_bytes, u64::try_from(text.len()).unwrap());

        std::fs::write(&path, format!("{text}\n")).unwrap();
        let outcome = load_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &DecodeOptions::default(),
            Some(ForcedInput::Cadir),
        )
        .expect("a stale sidecar does not refuse the load");
        assert!(matches!(outcome.content, Content::Neutral(_)));
        assert_eq!(outcome.ir(), &CadIr::empty());
        let loss = outcome
            .stale_sidecar
            .expect("the load reports the stale sidecar");
        assert_eq!(loss.code, cadmpeg_ir::source_fidelity::sidecar_stale_kind());
        assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
    }

    #[cfg(feature = "f3d")]
    #[test]
    fn t26_loader_retains_native_source_image_bytes_via_shared_root_arc() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("part.f3d");
        let bytes =
            include_bytes!("../../cadmpeg-codec-f3d/tests/golden/fixtures/topology_base.f3d");
        std::fs::write(&path, bytes).unwrap();
        let loaded = load_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &DecodeOptions::default(),
            None,
        )
        .unwrap();
        assert_eq!(loaded.input_bytes, u64::try_from(bytes.len()).unwrap());
        let retained = loaded
            .fidelity()
            .expect("decoded fidelity")
            .retained_record("f3d:file:source-image#0")
            .expect("source_image retained")
            .data()
            .expect("inline source_image");
        assert_eq!(retained, bytes.as_slice());
    }

    #[test]
    fn detection_refusal_types_unregistered_and_unrecognized_inputs() {
        use crate::application::refusal::RefusalCode;
        use cadmpeg_core::serde_erase::json;
        use cadmpeg_registry::ResolveSourceError;

        let unregistered = super::detection_refusal(
            std::path::Path::new("part.bin"),
            ResolveSourceError::Unregistered(cadmpeg_ir::format_id!("step")),
        );
        assert_eq!(unregistered.exit_code(), 2);
        let refusal = unregistered.refusal().expect("typed unregistered refusal");
        assert_eq!(refusal.code(), RefusalCode::UnregisteredInputFormat);
        let report = json::to_value(refusal.report()).unwrap();
        assert_eq!(report["stage"], "detect");
        assert_eq!(report["code"], "unregistered_input_format");
        assert_eq!(report["format"], "step");
        assert!(unregistered
            .to_string()
            .contains("forced input format step is not in this catalog"));

        let catalog = InputCatalog::with_builtins();
        let unrecognized = super::unrecognized_input(&catalog, std::path::Path::new("garbage.bin"));
        assert_eq!(unrecognized.exit_code(), 2);
        assert_eq!(unrecognized.code(), RefusalCode::UnrecognizedInput);
        let report = json::to_value(unrecognized.report()).unwrap();
        assert_eq!(report["stage"], "detect");
        assert_eq!(report["code"], "unrecognized_input");
        assert!(unrecognized.to_string().contains("supported formats: "));
    }

    #[cfg(all(feature = "fcstd", feature = "f3d"))]
    #[test]
    fn load_artifact_types_ambiguous_detection_with_candidates_and_confidence() {
        use crate::application::refusal::RefusalCode;
        use cadmpeg_core::serde_erase::json;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("markerless.zip");
        std::fs::write(&path, b"PK\x03\x04 markerless").unwrap();
        let error = load_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &DecodeOptions::default(),
            None,
        )
        .expect_err("ambiguous zip");
        assert_eq!(error.exit_code(), 2);
        let refusal = error.refusal().expect("typed ambiguous refusal");
        assert_eq!(refusal.code(), RefusalCode::AmbiguousInput);
        let report = json::to_value(refusal.report()).unwrap();
        assert_eq!(report["stage"], "detect");
        assert_eq!(report["code"], "ambiguous_input");
        assert_eq!(report["detection"]["confidence"], "low");
        let candidates: Vec<&str> = report["detection"]["candidates"]
            .as_array()
            .expect("candidates array")
            .iter()
            .map(|item| item.as_str().expect("format id string"))
            .collect();
        assert!(
            candidates.contains(&"f3d") && candidates.contains(&"fcstd"),
            "{candidates:?}"
        );
    }
}
