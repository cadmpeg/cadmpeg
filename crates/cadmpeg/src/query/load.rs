// SPDX-License-Identifier: Apache-2.0
//! Native CAD input for the CADIR-accepting `query` views.
//!
//! Semantic views reuse [`load_query_input`]. A [`QueryInput::Native`] value
//! already holds the decoded [`CadIr`](cadmpeg_ir::CadIr); a [`QueryInput::Json`]
//! value is the artifact bytes, unread as a document.

use std::fs::File;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, View};
use cadmpeg_ir::hash::finite_json::CanonicalJsonError;
use cadmpeg_ir::{ArenaHome, ArenaName, CadIr, CensusKey, DecodeOptions};
use cadmpeg_registry::{
    ForcedInput, InputCatalog, ResolveSourceError, ResolvedSource, DETECTION_PREFIX_LEN,
};

use crate::application::document::LoadedDocument;
use crate::application::refusal::ApplicationError;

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
    /// Resource-limit profile for a native decode: `desktop` (generous, the
    /// default) or `service` (tight ceilings for unattended use).
    #[arg(long, value_enum, default_value_t = crate::LimitProfile::Desktop)]
    limits: crate::LimitProfile,
    /// Override the profile's maximum number of physical input bytes for a
    /// native decode.
    #[arg(long)]
    max_input_bytes: Option<u64>,
}

#[cfg(test)]
impl QueryDecodeArgs {
    /// A desktop profile with no forced format.
    pub(super) const fn for_test() -> Self {
        Self {
            input_format: None,
            limits: crate::LimitProfile::Desktop,
            max_input_bytes: None,
        }
    }
}

impl QueryDecodeArgs {
    /// The same limits with `input_format` replaced.
    pub(super) const fn with_format(self, input_format: Option<ForcedInput>) -> Self {
        Self {
            input_format,
            limits: self.limits,
            max_input_bytes: self.max_input_bytes,
        }
    }

    fn options(self) -> DecodeOptions {
        crate::DecodePolicyArgs {
            no_salvage: false,
            limits: self.limits,
            max_input_bytes: self.max_input_bytes,
        }
        .options_for(cadmpeg_core::decode::DecodeDemand::at(
            cadmpeg_core::decode::DecodeDepth::Design,
        ))
    }
}

/// One query input: artifact bytes, or a native file decoded at design depth.
pub(super) enum QueryInput {
    /// A command report, CADIR JSON document, or decode sidecar.
    Json(Vec<u8>),
    /// A native CAD file decoded at design depth.
    Native(Box<LoadedDocument>),
}

/// Loads `path` for a CADIR-accepting query view.
///
/// `-` is a JSON artifact from standard input. An explicit [`QueryDecodeArgs::input_format`]
/// decodes through [`crate::loader::load_artifact`] at design depth. Otherwise
/// native format detection runs first, and an unrecognized JSON object is a
/// JSON artifact.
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
    if decode.input_format.is_none() && is_json_artifact(inputs, path, decode)? {
        return Ok(QueryInput::Json(
            read_input(path).map_err(ApplicationError::from)?,
        ));
    }
    let document =
        crate::loader::load_artifact(inputs, path, &decode.options(), decode.input_format)?;
    Ok(QueryInput::Native(Box::new(document)))
}

/// The caller's `--max-input-bytes` applies only after a native codec is selected.
/// Detection reads a bounded prefix under the profile cap.
fn detection_policy(decode: &QueryDecodeArgs) -> DecodePolicy {
    let mut policy = decode.options().policy;
    policy.limits.max_input_bytes = decode.limits.limits(None).max_input_bytes;
    policy
}

/// Whether unforced detection selects no native codec and the prefix is a JSON object.
///
/// Command reports and decode sidecars take this path. Plain-JSON `SolidCraft`
/// and `{`-prefixed IGES take the native path when a codec recognizes them.
pub(super) fn is_json_artifact(
    inputs: &InputCatalog,
    path: &Path,
    decode: &QueryDecodeArgs,
) -> Result<bool, ApplicationError> {
    let policy = detection_policy(decode);
    Ok(matches!(
        peek_source(inputs, path, &policy, decode.options().demand)?,
        ResolvedSource::Cadir
    ))
}

fn peek_source<'a>(
    inputs: &'a InputCatalog,
    path: &Path,
    policy: &DecodePolicy,
    demand: DecodeDemand,
) -> Result<ResolvedSource<'a>, ApplicationError> {
    let arena = DecodeArena::new();
    let companions = crate::loader::companions::Directory::beside(path);
    let ctx = DecodeContext::new(&arena, policy, demand).with_companions(&companions);
    let resolved = classify(&ctx, inputs, path).map_err(|error| match error {
        ClassifyError::Application(error) => error,
        ClassifyError::Ambiguous(error) => {
            ApplicationError::from(crate::loader::detection_failure(&error))
        }
    });
    let finished = ctx.finish_session();
    match (resolved, finished) {
        (Ok(source), Ok(())) => Ok(source),
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(ApplicationError::from(error)),
    }
}

fn peek_source_allow_ambiguous<'a>(
    inputs: &'a InputCatalog,
    path: &Path,
    policy: &DecodePolicy,
    demand: DecodeDemand,
) -> Result<Option<ResolvedSource<'a>>, ApplicationError> {
    let arena = DecodeArena::new();
    let companions = crate::loader::companions::Directory::beside(path);
    let ctx = DecodeContext::new(&arena, policy, demand).with_companions(&companions);
    let resolved = match classify(&ctx, inputs, path) {
        Ok(source) => Ok(Some(source)),
        Err(ClassifyError::Ambiguous(_)) => Ok(None),
        Err(ClassifyError::Application(error)) => Err(error),
    };
    let finished = ctx.finish_session();
    match (resolved, finished) {
        (Ok(source), Ok(())) => Ok(source),
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(ApplicationError::from(error)),
    }
}

enum ClassifyError {
    Ambiguous(ResolveSourceError),
    Application(ApplicationError),
}

fn classify<'a>(
    ctx: &DecodeContext<'_>,
    inputs: &'a InputCatalog,
    path: &Path,
) -> Result<ResolvedSource<'a>, ClassifyError> {
    let mut file = File::open(path)
        .with_context(|| format!("opening {}", path.display()))
        .map_err(|error| ClassifyError::Application(ApplicationError::from(error)))?;
    let prefix =
        cadmpeg_container::compound::read_detection_prefix(ctx, &mut file, DETECTION_PREFIX_LEN)
            .map_err(|error| ClassifyError::Application(ApplicationError::from(error)))?;
    inputs
        .resolve_seekable_source(ctx, View::over_retained(&prefix), &mut file, None)
        .map_err(|error| match error {
            ResolveSourceError::Codec(error) => {
                ClassifyError::Application(ApplicationError::from(error))
            }
            ResolveSourceError::Ambiguous(_) => ClassifyError::Ambiguous(error),
            error => ClassifyError::Application(ApplicationError::from(
                crate::loader::detection_failure(&error),
            )),
        })
}

/// CADIR JSON bytes for a view that projects records.
///
/// A native document is serialized in memory. A JSON artifact is returned as
/// read, after a report or a sidecar is refused.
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
        QueryInput::Native(document) => canonical_json(&document.ir),
    }
}

/// Refuses a native CAD file on a view that reads only JSON artifacts.
pub(super) fn refuse_native(
    inputs: &InputCatalog,
    path: &Path,
    view: &str,
    accepts: &str,
) -> Result<()> {
    if path == Path::new("-") {
        return Ok(());
    }
    let decode = QueryDecodeArgs {
        input_format: None,
        limits: crate::LimitProfile::Desktop,
        max_input_bytes: None,
    };
    let is_json = match peek_source_allow_ambiguous(
        inputs,
        path,
        &detection_policy(&decode),
        decode.options().demand,
    ) {
        Ok(Some(ResolvedSource::Cadir)) => true,
        Ok(Some(_) | None) => false,
        Err(error) => return Err(anyhow::anyhow!("{error:#}")),
    };
    if is_json {
        return Ok(());
    }
    bail!(
        "{} is not a JSON artifact; `query {view}` reads {accepts}, not a native CAD file",
        path.display()
    )
}

fn canonical_json(ir: &CadIr) -> Result<Vec<u8>, ApplicationError> {
    match ir.to_canonical_json() {
        Ok(text) => Ok(text.into_bytes()),
        Err(CanonicalJsonError::Resource(error)) => Err(ApplicationError::from(error)),
        Err(error) => Err(ApplicationError::from(anyhow::Error::from(error))),
    }
}

/// Arena lengths of `ir`, in the order `query counts` prints a CADIR document.
///
/// `design.names` serializes as a pair list. Its length is the entry count.
pub(super) fn arena_counts(ir: &CadIr) -> Vec<(String, String, u64)> {
    let census = ir.census();
    let mut rows = Vec::new();
    for home in ArenaHome::ALL {
        let mut arenas: Vec<(&str, u64)> = ArenaName::ALL
            .iter()
            .copied()
            .filter(|name| name.home() == home)
            .map(|name| {
                let entries = census
                    .get(&CensusKey::arena(name))
                    .copied()
                    .map_or(0, cadmpeg_core::decode::u64_from_index);
                (name.key(), entries)
            })
            .collect();
        if home == ArenaHome::Design {
            arenas.push((
                "names",
                cadmpeg_core::decode::u64_from_index(ir.design.names.entries().len()),
            ));
        }
        arenas.sort_by(|left, right| left.0.cmp(right.0));
        for (arena, entries) in arenas {
            rows.push((home.as_str().to_owned(), arena.to_owned(), entries));
        }
    }
    for (codec, namespace) in &ir.native.0 {
        for (arena, records) in namespace.arenas() {
            rows.push((
                format!("native.{}", codec.as_str()),
                arena.as_str().to_owned(),
                cadmpeg_core::decode::u64_from_index(records.len()),
            ));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::{
        arena_counts, is_json_artifact, load_query_input, QueryDecodeArgs, QueryInput,
        DETECTION_PREFIX_LEN,
    };
    use crate::query::{detect, Artifact};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::ids::Identity;
    use cadmpeg_ir::native::NativeRecord;
    use cadmpeg_ir::CadIr;
    use cadmpeg_registry::InputCatalog;
    use std::path::Path;

    fn decode_args() -> QueryDecodeArgs {
        QueryDecodeArgs {
            input_format: None,
            limits: crate::LimitProfile::Desktop,
            max_input_bytes: None,
        }
    }

    #[test]
    fn whitespace_before_an_object_is_an_artifact() {
        let directory = tempfile::tempdir().unwrap();
        let json = directory.path().join("doc.json");
        std::fs::write(&json, b"\n\t {\"ir_version\":\"11\"}").unwrap();
        assert!(is_json_artifact(&InputCatalog::with_builtins(), &json, &decode_args()).unwrap());

        let step = directory.path().join("prefix.bin");
        std::fs::write(&step, b"\nISO-10303-21;").unwrap();
        assert!(!is_json_artifact(&InputCatalog::with_builtins(), &step, &decode_args()).unwrap());

        let empty = directory.path().join("empty");
        std::fs::write(&empty, b"   \n").unwrap();
        assert!(!is_json_artifact(&InputCatalog::with_builtins(), &empty, &decode_args()).unwrap());
    }

    #[test]
    fn whitespace_past_the_detection_prefix_is_not_an_artifact() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("padded.json");
        let mut bytes = vec![b' '; DETECTION_PREFIX_LEN];
        bytes.push(b'{');
        std::fs::write(&path, bytes).unwrap();
        assert!(!is_json_artifact(&InputCatalog::with_builtins(), &path, &decode_args()).unwrap());
    }

    #[test]
    fn json_object_stays_on_the_artifact_path() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("doc.json");
        std::fs::write(&path, b"\n{\"ir_version\":\"11\"}").unwrap();
        let input =
            load_query_input(&InputCatalog::with_builtins(), &path, &decode_args()).unwrap();
        assert!(matches!(input, QueryInput::Json(_)));
    }

    #[test]
    fn a_leading_utf8_bom_is_stripped_on_the_artifact_path() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("doc.json");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"\n{\"ir_version\":\"11\"}");
        std::fs::write(&path, bytes).unwrap();
        let input =
            load_query_input(&InputCatalog::with_builtins(), &path, &decode_args()).unwrap();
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
            .namespace_mut(cadmpeg_ir::codec_id!("step"))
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
        let probed = super::super::probe_rows(&probe);
        let counted = arena_counts(&ir);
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

    fn design_entities(rows: &[(String, String, u64)]) -> u64 {
        rows.iter()
            .filter(|row| row.0 == "design")
            .map(|row| row.2)
            .sum()
    }
}
