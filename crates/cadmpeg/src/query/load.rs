// SPDX-License-Identifier: Apache-2.0
//! Native CAD input for the CADIR-accepting `query` views.
//!
//! Semantic views reuse [`load_query_input`]. A [`QueryInput::Native`] value
//! already holds the decoded [`CadIr`](cadmpeg_ir::CadIr); a [`QueryInput::Json`]
//! value is the artifact bytes, unread as a document.

use std::fs::File;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::hash::finite_json::CanonicalJsonError;
use cadmpeg_ir::{CadIr, DecodeOptions};
use cadmpeg_registry::{ForcedInput, InputCatalog, ResolveSourceError, ResolvedSource};

use crate::application::document::LoadedDocument;
use crate::application::refusal::{prefer_resource_limit, ApplicationError};

use super::document::reject_non_cadir;
use super::read_input;

/// Native-decode selection for a query view that accepts a CAD file.
///
/// These flags select a native decode. A JSON artifact keeps the query
/// reader's own limits.
#[derive(Debug, Clone, Copy, clap::Args)]
pub(super) struct QueryDecodeArgs {
    /// Treat a native CAD file as this format.
    ///
    /// `-` reads a JSON artifact from standard input. Without this flag,
    /// native format detection runs first. An unrecognized JSON object is
    /// a JSON artifact.
    #[arg(
        long,
        visible_alias = "from",
        value_parser = crate::input_format::input_format_parser()
    )]
    pub(super) input_format: Option<ForcedInput>,
    #[command(flatten)]
    pub(super) policy: crate::DecodePolicyArgs,
}

impl QueryDecodeArgs {
    pub(super) const DESKTOP: Self = Self {
        input_format: None,
        policy: crate::DecodePolicyArgs::DESKTOP,
    };

    pub(super) fn options(self) -> DecodeOptions {
        self.policy
            .options_for(cadmpeg_core::decode::DecodeDemand::at(
                cadmpeg_core::decode::DecodeDepth::Design,
            ))
    }
}

pub(super) enum QueryInput {
    Json(Vec<u8>),
    Native(Box<LoadedDocument>),
}

pub(super) fn load_query_input(
    inputs: &InputCatalog,
    path: &Path,
    decode: &QueryDecodeArgs,
) -> Result<QueryInput, ApplicationError> {
    if path == Path::new("-") {
        if decode.input_format.is_some() {
            return Err(ApplicationError::from(anyhow!(
                "`-` reads a JSON artifact from standard input; pass a file path with --input-format"
            )));
        }
        return Ok(QueryInput::Json(
            read_input(path).map_err(ApplicationError::from)?,
        ));
    }
    match decode.input_format {
        Some(ForcedInput::Cadir) => Ok(QueryInput::Json(
            read_input(path).map_err(ApplicationError::from)?,
        )),
        Some(ForcedInput::Codec(_)) => {
            let document =
                crate::loader::load_artifact(inputs, path, &decode.options(), decode.input_format)?;
            Ok(QueryInput::Native(Box::new(document)))
        }
        None => {
            let peeked =
                peek_source(inputs, path, decode).map_err(|error| map_peek_error(path, error))?;
            if matches!(peeked.source, ResolvedSource::Cadir) {
                return Ok(QueryInput::Json(
                    read_input(path).map_err(ApplicationError::from)?,
                ));
            }
            let document =
                crate::loader::load_resolved_artifact(inputs, path, &decode.options(), peeked)?;
            Ok(QueryInput::Native(Box::new(document)))
        }
    }
}

fn detection_policy(decode: &QueryDecodeArgs) -> DecodePolicy {
    let mut policy = decode.options().policy;
    policy.limits.max_input_bytes = decode.policy.limits.profile.limits(None).max_input_bytes;
    policy
}

pub(super) fn is_json_artifact(
    inputs: &InputCatalog,
    path: &Path,
    decode: &QueryDecodeArgs,
) -> Result<bool, ApplicationError> {
    match peek_source(inputs, path, decode) {
        Ok(peeked) => Ok(matches!(peeked.source, ResolvedSource::Cadir)),
        Err(error) => Err(map_peek_error(path, error)),
    }
}

fn map_peek_error(path: &Path, error: anyhow::Error) -> ApplicationError {
    match error.downcast::<ResolveSourceError>() {
        Ok(unresolved) => crate::loader::detection_refusal(path, unresolved),
        Err(error) => match error.downcast::<cadmpeg_core::CodecError>() {
            Ok(codec) => ApplicationError::from_detection_codec_failure(path, codec),
            Err(error) => ApplicationError::from(error),
        },
    }
}

fn peek_source<'a>(
    inputs: &'a InputCatalog,
    path: &Path,
    decode: &QueryDecodeArgs,
) -> Result<crate::loader::ResolvedFile<'a>> {
    let arena = DecodeArena::new();
    let policy = detection_policy(decode);
    let companions = crate::loader::companions::Directory::beside(path);
    let ctx =
        DecodeContext::new(&arena, &policy, decode.options().demand).with_companions(&companions);
    let resolved = classify(&ctx, inputs, path);
    prefer_resource_limit(resolved, ctx.finish_session())
}

fn classify<'a>(
    ctx: &DecodeContext<'_>,
    inputs: &'a InputCatalog,
    path: &Path,
) -> Result<crate::loader::ResolvedFile<'a>> {
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let (prefix, source) = cadmpeg_registry::read_and_resolve_seekable_source(
        inputs, ctx, &mut file, None,
    )
    .map_err(|error| match error {
        ResolveSourceError::Codec(error) => anyhow::Error::from(error),
        unresolved => anyhow::Error::from(unresolved),
    })?;
    Ok(crate::loader::ResolvedFile {
        file,
        prefix,
        source,
    })
}

pub(super) fn load_cadir_bytes(
    inputs: &InputCatalog,
    path: &Path,
    decode: &QueryDecodeArgs,
    view: &str,
) -> Result<Vec<u8>, ApplicationError> {
    match load_query_input(inputs, path, decode)? {
        QueryInput::Json(bytes) => {
            reject_non_cadir(&bytes, path, view).map_err(ApplicationError::from)?;
            Ok(bytes)
        }
        QueryInput::Native(document) => canonical_json(document.ir()),
    }
}

fn canonical_json(ir: &CadIr) -> Result<Vec<u8>, ApplicationError> {
    match ir.to_canonical_json() {
        Ok(text) => Ok(text.into_bytes()),
        Err(CanonicalJsonError::Resource(error)) => Err(ApplicationError::from(error)),
        Err(error) => Err(ApplicationError::from(anyhow::Error::from(error))),
    }
}

pub(super) fn refuse_native(
    inputs: &InputCatalog,
    path: &Path,
    view: &str,
    accepts: &str,
    produce: &str,
) -> Result<()> {
    if path == Path::new("-") {
        return Ok(());
    }
    let is_json = match peek_source(inputs, path, &QueryDecodeArgs::DESKTOP) {
        Ok(peeked) => matches!(peeked.source, ResolvedSource::Cadir),
        Err(error) if error.is::<ResolveSourceError>() => false,
        Err(error) => return Err(error),
    };
    if is_json {
        return Ok(());
    }
    bail!(
        "{} is not a JSON artifact; `query {view}` reads {accepts}, not a native CAD file; \
         run: {}",
        path.display(),
        produce.replace("FILE", &path.display().to_string())
    )
}

#[cfg(test)]
mod tests {
    use super::{is_json_artifact, load_query_input, QueryDecodeArgs, QueryInput};
    use crate::application::document::{Content, LoadedDocument};
    use crate::query::{detect, probe_rows, Artifact, CadirProbe};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::ids::Identity;
    use cadmpeg_ir::native::NativeRecord;
    use cadmpeg_ir::CadIr;
    use cadmpeg_registry::InputCatalog;
    use cadmpeg_registry::DETECTION_PREFIX_LEN;
    use std::path::Path;

    #[test]
    fn whitespace_past_the_detection_prefix_is_not_an_artifact() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("padded.json");
        let mut bytes = vec![b' '; DETECTION_PREFIX_LEN];
        bytes.push(b'{');
        std::fs::write(&path, bytes).unwrap();
        assert!(!is_json_artifact(
            &InputCatalog::with_builtins(),
            &path,
            &QueryDecodeArgs::DESKTOP
        )
        .unwrap());
    }

    #[test]
    fn a_leading_utf8_bom_is_stripped_on_the_artifact_path() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("doc.json");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"\n{\"ir_version\":\"11\"}");
        std::fs::write(&path, bytes).unwrap();
        let input = load_query_input(
            &InputCatalog::with_builtins(),
            &path,
            &QueryDecodeArgs::DESKTOP,
        )
        .unwrap();
        let QueryInput::Json(read) = input else {
            panic!("a BOM-prefixed object is a JSON artifact");
        };
        assert!(!read.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert!(read.starts_with(b"\n{"));
    }

    #[test]
    fn arena_counts_match_the_json_probe() {
        let mut ir = CadIr::empty();
        ir.design.names = json::from_value(cadmpeg_core::json!([[
            {"kind": "face", "value": "test:geometry:face#1"},
            {"native": {"codec": "step", "value": {"kind": "text", "value": "box"}}}
        ]]))
        .unwrap();
        assert_eq!(ir.design.names.entries().len(), 1);
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("step"))
            .arenas_mut()
            .insert(
                cadmpeg_core::nonblank_literal!("records"),
                vec![NativeRecord::new(
                    Identity::new("test:native:record#1").unwrap(),
                    serde_json::Map::new(),
                )
                .unwrap()],
            );
        let text = ir.to_canonical_json().unwrap();
        let Artifact::Cadir(probe) = detect(text.as_bytes(), Path::new("doc.cadir.json")).unwrap()
        else {
            panic!("a serialized document is CADIR");
        };
        let probed = probe_rows(&probe);
        let counted =
            probe_rows(&CadirProbe::of(&LoadedDocument::new(Content::Neutral(ir), 0)).unwrap());
        assert_eq!(probed, counted);
        assert_eq!(design_entities(&probed), design_entities(&counted));
        assert_eq!(
            counted
                .iter()
                .find(|row| row.0 == "design" && row.1 == "names")
                .map(|row| row.2),
            Some(1)
        );
    }

    #[test]
    fn canonical_json_preserves_past_bound_exit_code() {
        let mut ir = CadIr::empty();
        let mut nested = serde_json::Value::Null;
        for _ in 0..=cadmpeg_ir::bounds::MAX_DOCUMENT_DEPTH {
            nested = serde_json::Value::Array(vec![nested]);
        }
        let mut fields = serde_json::Map::new();
        fields.insert("deep".to_owned(), nested);
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("step"))
            .arenas_mut()
            .insert(
                cadmpeg_core::nonblank_literal!("records"),
                vec![
                    NativeRecord::new(Identity::new("test:native:deep#1").unwrap(), fields)
                        .unwrap(),
                ],
            );
        let err = super::canonical_json(&ir).unwrap_err();
        assert_eq!(err.exit_code(), 2);
    }

    fn design_entities(rows: &[(String, String, u64)]) -> u64 {
        rows.iter()
            .filter(|row| row.0 == "design")
            .map(|row| row.2)
            .sum()
    }

    #[cfg(all(feature = "fcstd", feature = "f3d"))]
    #[test]
    fn ambiguous_input_is_a_typed_refusal_in_load_query_input_and_is_json_artifact() {
        use crate::application::refusal::RefusalCode;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("markerless.zip");
        std::fs::write(&path, b"PK\x03\x04 markerless").unwrap();
        let catalog = InputCatalog::with_builtins();

        let err = match load_query_input(&catalog, &path, &QueryDecodeArgs::DESKTOP) {
            Ok(_) => panic!("ambiguous zip must fail"),
            Err(err) => err,
        };
        assert_eq!(err.exit_code(), 2);
        assert_eq!(
            err.refusal().expect("typed refusal").code(),
            RefusalCode::AmbiguousInput
        );

        let err = is_json_artifact(&catalog, &path, &QueryDecodeArgs::DESKTOP)
            .expect_err("ambiguous zip must fail");
        assert_eq!(err.exit_code(), 2);
        assert_eq!(
            err.refusal().expect("typed refusal").code(),
            RefusalCode::AmbiguousInput
        );
    }

    #[test]
    fn unrecognized_input_is_a_typed_refusal_in_load_query_input() {
        use crate::application::refusal::RefusalCode;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("garbage.bin");
        std::fs::write(&path, b"not a CAD file").unwrap();
        let err = match load_query_input(
            &InputCatalog::with_builtins(),
            &path,
            &QueryDecodeArgs::DESKTOP,
        ) {
            Ok(_) => panic!("unrecognized bytes must fail"),
            Err(err) => err,
        };
        assert_eq!(err.exit_code(), 2);
        assert_eq!(
            err.refusal().expect("typed refusal").code(),
            RefusalCode::UnrecognizedInput
        );
    }
}
