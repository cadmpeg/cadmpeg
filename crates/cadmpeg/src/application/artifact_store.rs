// SPDX-License-Identifier: Apache-2.0
//! CADIR-plus-sidecar persistence for the CLI.
//!
//! CADIR and its decode-fidelity sidecar are written as two separate atomic
//! renames. Those renames are not transactional: a crash between them can leave
//! a stale sidecar beside a newer CADIR. Digest verification on the next load
//! is what saves the caller, not a transactional pair: a sidecar that does not
//! describe the CADIR bytes is ignored with `sidecar.stale`, and the document
//! loads without it.

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, Spool};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{ExportPlan, PlannedOutput};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::report::export::{EntityCensus, ExportReport};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::source_fidelity::sidecar_stale_kind;
use cadmpeg_ir::{decode_sidecar_path, DecodeSidecar};
use sha2::{Digest, Sha256};

use super::document::LoadOrigin;
use super::refusal::ApplicationError;

/// File output path and its overwrite policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDestination {
    /// Output path.
    pub(crate) path: PathBuf,
    /// Replace an existing output.
    pub(super) overwrite: bool,
}

impl FileDestination {
    /// A file output at `path` that replaces an existing file when
    /// `overwrite` is set.
    #[must_use]
    pub(crate) const fn new(path: PathBuf, overwrite: bool) -> Self {
        Self { path, overwrite }
    }

    /// Checks the file output against its source and overwrite policy.
    pub(crate) fn check(&self, input: &Path) -> Result<()> {
        check_output_path(input, &self.path, self.overwrite)
    }

    /// Writes checked output bytes atomically.
    pub(crate) fn write(&self, input: &Path, bytes: &[u8]) -> Result<()> {
        self.write_with(input, |writer| Ok(writer.write_all(bytes)?))
    }

    /// Writes checked output atomically: `write` renders it into a buffered
    /// temporary file that replaces the output once `write` succeeds.
    pub(crate) fn write_with(
        &self,
        input: &Path,
        write: impl FnOnce(&mut dyn Write) -> Result<()>,
    ) -> Result<()> {
        self.check(input)?;
        write_atomic(&self.path, write)
    }
}

/// Where a command writes its JSON report.
///
/// A path of `-` is standard output. Every other path is a file, and the
/// file checks apply only to that file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReportDestination {
    /// Write the report to standard output.
    Stdout,
    /// Write the report to a file.
    File(FileDestination),
}

impl ReportDestination {
    /// `-` is standard output. Every other path is a file.
    pub(crate) fn from_file(file: FileDestination) -> Self {
        if file.path == Path::new("-") {
            Self::Stdout
        } else {
            Self::File(file)
        }
    }

    /// The file when this destination writes one.
    #[must_use]
    pub(crate) const fn file(&self) -> Option<&FileDestination> {
        match self {
            Self::Stdout => None,
            Self::File(file) => Some(file),
        }
    }
}

/// An optional file output admitted with its overwrite policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OptionalFileDestination(pub Option<FileDestination>);

impl clap::Args for OptionalFileDestination {
    fn augment_args(command: clap::Command) -> clap::Command {
        command
            .arg(
                clap::Arg::new("output")
                    .short('o')
                    .long("output")
                    .value_name("FILE")
                    .help("Output file; omit it or pass - for standard output")
                    .value_parser(clap::value_parser!(PathBuf)),
            )
            .arg(
                clap::Arg::new("force")
                    .long("force")
                    .help("Replace an existing output or report file")
                    .action(clap::ArgAction::SetTrue),
            )
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        Self::augment_args(command)
    }
}

fn file_from_matches(matches: &clap::ArgMatches, id: &str) -> Option<FileDestination> {
    matches.get_one::<PathBuf>(id).map(|path| FileDestination {
        path: path.clone(),
        overwrite: matches.get_flag("force"),
    })
}

impl clap::FromArgMatches for OptionalFileDestination {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        Ok(Self(
            file_from_matches(matches, "output").filter(|file| file.path != Path::new("-")),
        ))
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

/// The `--report FILE` argument. `-` is standard output.
fn report_arg(help: &'static str) -> clap::Arg {
    clap::Arg::new("report")
        .long("report")
        .value_name("FILE")
        .help(help)
        .value_parser(clap::value_parser!(PathBuf))
}

/// Primary and report files admitted under one overwrite policy.
#[derive(Debug)]
pub(crate) struct OutputDestinations {
    /// Optional primary file output.
    pub(crate) output: OptionalFileDestination,
    /// Optional command report destination.
    pub(crate) report: Option<ReportDestination>,
}

impl clap::Args for OutputDestinations {
    fn augment_args(command: clap::Command) -> clap::Command {
        OptionalFileDestination::augment_args(command).arg(report_arg(
            "Write the JSON command report to this file; - writes it to standard output when \
             no CAD output goes there",
        ))
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        Self::augment_args(command)
    }
}

impl clap::FromArgMatches for OutputDestinations {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        Ok(Self {
            output: OptionalFileDestination::from_arg_matches(matches)?,
            report: file_from_matches(matches, "report").map(ReportDestination::from_file),
        })
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

/// The report file of a command that prints its result on standard output,
/// with its overwrite policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportFile(pub(crate) Option<ReportDestination>);

impl clap::Args for ReportFile {
    fn augment_args(command: clap::Command) -> clap::Command {
        command
            .arg(report_arg("Write the JSON command report to this file"))
            .arg(
                clap::Arg::new("force")
                    .long("force")
                    .help("Replace an existing report file")
                    .action(clap::ArgAction::SetTrue),
            )
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        Self::augment_args(command)
    }
}

impl clap::FromArgMatches for ReportFile {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        Ok(Self(
            file_from_matches(matches, "report").map(ReportDestination::from_file),
        ))
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

/// A codec error while reading `path`. An I/O error names the path once; any
/// other error stays a [`CodecError`] for its classification.
pub(crate) fn read_error(path: &Path, error: CodecError) -> anyhow::Error {
    match error {
        CodecError::Io(error) => {
            anyhow::Error::new(error).context(format!("reading {}", path.display()))
        }
        error => anyhow::Error::new(error),
    }
}

/// Reads UTF-8 input under a typed input-byte limit.
pub(crate) fn read_bounded_text(path: &Path, max_bytes: u64) -> Result<String, CodecError> {
    let mut file = File::open(path)?;
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_input_bytes = max_bytes;
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let mut bytes = Vec::new();
    ctx.complete_input(&mut file, &mut bytes)?;
    let text =
        String::from_utf8(bytes).map_err(|_| CodecError::Malformed("input is not UTF-8".into()))?;
    ctx.finish_session()?;
    Ok(text)
}

/// The decode sidecar beside a CADIR document.
#[derive(Debug)]
pub(crate) enum SidecarLoad {
    /// No sidecar is beside the document.
    Absent,
    /// The sidecar describes the document's bytes.
    Matching(Box<DecodeSidecar>, Vec<LossNote>),
    /// The sidecar is ignored: the loss says why.
    Stale(LossNote),
}

/// Load and parse a decode sidecar, verifying it against CADIR bytes.
///
/// A sidecar that cannot be read, does not parse, or describes other bytes
/// is ignored with `sidecar.stale`.
///
/// # Errors
///
/// A CADIR path that names no file, or a resource refusal while reading the
/// sidecar.
pub(crate) fn load_matching_sidecar(
    cadir_path: &Path,
    cadir_bytes: &[u8],
    max_bytes: u64,
) -> Result<SidecarLoad, ApplicationError> {
    let Some(path) = decode_sidecar_path(cadir_path) else {
        return Err(anyhow!(
            "{} names no file, so it has no decode sidecar",
            cadir_path.display()
        )
        .into());
    };
    if !path.exists() {
        return Ok(SidecarLoad::Absent);
    }
    let stale = |reason: String| {
        SidecarLoad::Stale(
            LossNote::new(
                sidecar_stale_kind(),
                format!("decode sidecar {} is ignored: {reason}", path.display()),
            )
            .with_severity(Severity::Warning),
        )
    };
    let text = match read_bounded_text(&path, max_bytes) {
        Ok(text) => text,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error.into()),
        Err(error) => return Ok(stale(error.to_string())),
    };
    let (sidecar, notes) = match DecodeSidecar::read(&text) {
        Ok(sidecar) => sidecar,
        Err(error) => return Ok(stale(format!("it does not parse: {error}"))),
    };
    if !sidecar.matches(cadir_bytes) {
        return Ok(stale(format!(
            "it does not describe the bytes of {}",
            cadir_path.display()
        )));
    }
    Ok(SidecarLoad::Matching(Box::new(sidecar), notes))
}

/// Refuse to overwrite the input path, or an existing output without force.
fn check_output_path(input: &Path, output: &Path, force: bool) -> Result<()> {
    // A missing source is diagnosed by the loader. It cannot alias an
    // existing source file, so output preflight must not replace that
    // input error with a canonicalization failure.
    let input = input
        .exists()
        .then(|| {
            std::fs::canonicalize(input)
                .with_context(|| format!("canonicalizing {}", input.display()))
        })
        .transpose()?;
    let output_absolute = absolute_output_path(output)?;
    if input.as_ref() == Some(&output_absolute) {
        bail!("refusing to overwrite input {}", output_absolute.display());
    }
    if output.exists() && !force {
        bail!("{} exists; pass --force to overwrite", output.display());
    }
    Ok(())
}

/// Refuse two independently written outputs that resolve to one path.
pub(crate) fn check_distinct_output_paths(
    first: &Path,
    first_label: &str,
    second: &Path,
    second_label: &str,
) -> Result<()> {
    if absolute_output_path(first)? == absolute_output_path(second)? {
        bail!(
            "{first_label} and {second_label} resolve to the same path {}; choose distinct output paths",
            first.display()
        );
    }
    Ok(())
}

/// Refuse an output path whose directory cannot be opened.
pub(crate) fn check_output_directory(output: &Path) -> Result<()> {
    absolute_output_path(output).map(drop)
}

fn absolute_output_path(output: &Path) -> Result<PathBuf> {
    let parent = parent_dir(output);
    if output.exists() {
        Ok(std::fs::canonicalize(output)?)
    } else {
        Ok(std::fs::canonicalize(parent)
            .with_context(|| {
                format!(
                    "the directory {} of {} cannot be opened",
                    parent.display(),
                    output.display()
                )
            })?
            .join(
                output
                    .file_name()
                    .ok_or_else(|| anyhow!("output path has no filename"))?,
            ))
    }
}

/// The path of each output of `outputs`: an output the caller named is
/// written beside `destination` under that name, and the output the
/// destination names to `destination`.
pub(crate) fn output_paths(destination: &Path, outputs: &[PlannedOutput]) -> Vec<PathBuf> {
    outputs
        .iter()
        .map(|output| output_path(destination, output))
        .collect()
}

fn output_path(destination: &Path, output: &PlannedOutput) -> PathBuf {
    output.name.as_ref().map_or_else(
        || destination.to_owned(),
        |name| destination.with_file_name(name.as_str()),
    )
}

/// Refuse the outputs of a plan before any of them is written: an output at
/// the input path, an existing output without `--force`, two outputs at one
/// path, or an output at the path of the command report.
pub(crate) fn check_plan_outputs(
    input: &Path,
    destination: &FileDestination,
    report: Option<&FileDestination>,
    paths: &[PathBuf],
) -> Result<()> {
    let mut seen = std::collections::HashMap::new();
    let mut report_path = None;
    for path in paths {
        if path != &destination.path {
            check_output_path(input, path, destination.overwrite)?;
        }
        if paths.len() > 1 || report.is_some() {
            let absolute = absolute_output_path(path)?;
            if let Some(earlier) = seen.insert(absolute.clone(), path) {
                bail!(
                    "CAD output and CAD output resolve to the same path {}; choose distinct output paths",
                    earlier.display()
                );
            }
            if let Some(report) = report {
                if report_path.is_none() {
                    report_path = Some(absolute_output_path(&report.path)?);
                }
                if report_path.as_ref() == Some(&absolute) {
                    bail!(
                        "CAD output and command report resolve to the same path {}; choose distinct output paths",
                        path.display()
                    );
                }
            }
        }
    }
    Ok(())
}

/// Stage bytes then atomically replace `output`.
fn write_bytes_atomic(output: &Path, bytes: &[u8]) -> Result<()> {
    write_atomic(output, |writer| Ok(writer.write_all(bytes)?))
}

fn write_atomic(output: &Path, write: impl FnOnce(&mut dyn Write) -> Result<()>) -> Result<()> {
    let parent = parent_dir(output);
    let temporary = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("creating temporary output in {}", parent.display()))?;
    let mut buffered = BufWriter::with_capacity(1 << 20, temporary);
    write(&mut buffered)
        .with_context(|| format!("writing temporary output for {}", output.display()))?;
    buffered
        .into_inner()
        .map_err(io::IntoInnerError::into_error)
        .with_context(|| format!("writing temporary output for {}", output.display()))?
        .persist(output)
        .map_err(|error| error.error)
        .with_context(|| format!("persisting temporary output to {}", output.display()))?;
    Ok(())
}

/// One file an export wrote: its path, the census of the output it holds,
/// and the SHA-256 of its bytes.
pub(crate) struct WrittenFile {
    pub(crate) path: PathBuf,
    pub(crate) entities: usize,
    pub(crate) sha256: Sha256Digest,
}

const SPOOL_CHUNK_BYTES: usize = 4 << 20;
const SPOOL_INFLIGHT_CHUNKS: usize = 4;

#[derive(Debug)]
enum SpoolChunk {
    Owned(Vec<u8>),
    Shared(std::sync::Arc<Vec<u8>>),
}

impl SpoolChunk {
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Owned(buf) => buf.as_slice(),
            Self::Shared(buf) => buf.as_slice(),
        }
    }
}

#[derive(Debug)]
struct SpoolWriter {
    tx: Option<std::sync::mpsc::SyncSender<SpoolChunk>>,
    recycle: std::sync::mpsc::Receiver<Vec<u8>>,
    handle: Option<std::thread::JoinHandle<io::Result<tempfile::NamedTempFile>>>,
}

impl SpoolWriter {
    fn start(file: tempfile::NamedTempFile) -> io::Result<Self> {
        let (data_tx, data_rx) = std::sync::mpsc::sync_channel::<SpoolChunk>(SPOOL_INFLIGHT_CHUNKS);
        let (recycle_tx, recycle_rx) =
            std::sync::mpsc::sync_channel::<Vec<u8>>(SPOOL_INFLIGHT_CHUNKS);
        let handle = std::thread::Builder::new()
            .name("cadmpeg-spool".into())
            .spawn(move || {
                let mut file = file;
                while let Ok(chunk) = data_rx.recv() {
                    file.write_all(chunk.as_slice())?;
                    if let SpoolChunk::Owned(mut buf) = chunk {
                        buf.clear();
                        if let Err(err) = recycle_tx.try_send(buf) {
                            drop(err);
                        }
                    }
                }
                Ok(file)
            })?;
        Ok(Self {
            tx: Some(data_tx),
            recycle: recycle_rx,
            handle: Some(handle),
        })
    }

    fn finish(&mut self) -> io::Result<tempfile::NamedTempFile> {
        drop(self.tx.take());
        let Some(handle) = self.handle.take() else {
            return Err(io::Error::other("spool writer already finished"));
        };
        handle
            .join()
            .map_err(|_| io::Error::other("spool writer thread panicked"))?
    }
}

impl Drop for SpoolWriter {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(handle) = self.handle.take() {
            drop(handle.join());
        }
    }
}

#[derive(Debug)]
enum SpoolStorage {
    Buffered {
        file: tempfile::NamedTempFile,
        buf: Vec<u8>,
    },
    Pipelined {
        writer: SpoolWriter,
        buf: Vec<u8>,
    },
    Closed,
}

/// The temporary file beside a CADIR output that receives the payload as
/// the decode and the plan render it. Standard output has none: its plan
/// holds the payload.
#[derive(Debug)]
pub(crate) struct PayloadSpool {
    dir: PathBuf,
    storage: RefCell<SpoolStorage>,
    /// The spool holds bytes appended since its file was created.
    holds: Cell<bool>,
    failure: RefCell<Option<io::Error>>,
}

impl PayloadSpool {
    /// The spool of a payload for `output`; `None` where its temporary file
    /// cannot be created, and the plan then holds the payload.
    pub(crate) fn beside(output: &Path) -> Option<Self> {
        let dir = parent_dir(output).to_owned();
        let file = Self::create(&dir).ok()?;
        Some(Self {
            dir,
            storage: RefCell::new(SpoolStorage::Buffered {
                file,
                buf: Vec::new(),
            }),
            holds: Cell::new(false),
            failure: RefCell::new(None),
        })
    }

    fn create(dir: &Path) -> io::Result<tempfile::NamedTempFile> {
        tempfile::NamedTempFile::new_in(dir)
    }

    fn record(&self, result: io::Result<()>) {
        if let Err(error) = result {
            self.failure.borrow_mut().get_or_insert(error);
        }
    }

    /// Atomically replaces `output` with the spooled payload, or refuses
    /// with the first failure of a write to it.
    fn persist(self, output: &Path) -> Result<()> {
        if let Some(error) = self.failure.into_inner() {
            return Err(error)
                .with_context(|| format!("writing temporary output for {}", output.display()));
        }
        let mut file = match self.storage.into_inner() {
            SpoolStorage::Buffered { mut file, buf } => {
                if !buf.is_empty() {
                    file.write_all(&buf).with_context(|| {
                        format!("writing temporary output for {}", output.display())
                    })?;
                }
                file
            }
            SpoolStorage::Pipelined { mut writer, buf } => {
                if !buf.is_empty() {
                    if let Some(tx) = &writer.tx {
                        if let Err(err) = tx.send(SpoolChunk::Owned(buf)) {
                            drop(err);
                        }
                    }
                }
                writer
                    .finish()
                    .with_context(|| format!("writing temporary output for {}", output.display()))?
            }
            SpoolStorage::Closed => {
                return Err(io::Error::other("spool writer closed"))
                    .with_context(|| format!("writing temporary output for {}", output.display()));
            }
        };
        file.flush()
            .with_context(|| format!("flushing temporary output for {}", output.display()))?;
        file.persist(output)
            .map_err(|error| error.error)
            .with_context(|| format!("persisting temporary output to {}", output.display()))?;
        Ok(())
    }

    fn flush_chunk(&self, storage: &mut SpoolStorage) {
        match storage {
            SpoolStorage::Buffered { file, buf } => {
                if buf.is_empty() {
                    return;
                }
                if cadmpeg_core::parallelism() > 1 {
                    let SpoolStorage::Buffered { file, buf } =
                        std::mem::replace(storage, SpoolStorage::Closed)
                    else {
                        return;
                    };
                    match SpoolWriter::start(file) {
                        Ok(writer) => {
                            let next = writer
                                .recycle
                                .try_recv()
                                .unwrap_or_else(|_| Vec::with_capacity(SPOOL_CHUNK_BYTES));
                            if writer
                                .tx
                                .as_ref()
                                .is_none_or(|tx| tx.send(SpoolChunk::Owned(buf)).is_err())
                            {
                                let mut writer = writer;
                                let err = writer
                                    .finish()
                                    .err()
                                    .unwrap_or_else(|| io::Error::other("spool writer closed"));
                                self.record(Err(err));
                                return;
                            }
                            *storage = SpoolStorage::Pipelined { writer, buf: next };
                        }
                        Err(err) => self.record(Err(err)),
                    }
                } else {
                    let result = file.write_all(buf);
                    buf.clear();
                    self.record(result);
                }
            }
            SpoolStorage::Pipelined { writer, buf } => {
                if buf.is_empty() {
                    return;
                }
                let next = writer
                    .recycle
                    .try_recv()
                    .unwrap_or_else(|_| Vec::with_capacity(SPOOL_CHUNK_BYTES));
                let full = std::mem::replace(buf, next);
                if writer
                    .tx
                    .as_ref()
                    .is_none_or(|tx| tx.send(SpoolChunk::Owned(full)).is_err())
                {
                    let err = writer
                        .finish()
                        .err()
                        .unwrap_or_else(|| io::Error::other("spool writer closed"));
                    self.record(Err(err));
                    *storage = SpoolStorage::Closed;
                }
            }
            SpoolStorage::Closed => {}
        }
    }
}

impl Spool for PayloadSpool {
    /// Discards the spooled bytes by replacing the file with a new one. A
    /// file truncated to zero length is written back to the disk when it is
    /// closed on some file systems (ext4 `auto_da_alloc`), which blocks the
    /// rename for as long as the write-back takes.
    fn restart(&self) {
        if self.failure.borrow().is_some() || !self.holds.get() {
            return;
        }
        match Self::create(&self.dir) {
            Ok(file) => {
                *self.storage.borrow_mut() = SpoolStorage::Buffered {
                    file,
                    buf: Vec::new(),
                };
                self.holds.set(false);
            }
            Err(error) => self.record(Err(error)),
        }
    }

    fn append(&self, bytes: &[u8]) {
        if self.failure.borrow().is_some() || bytes.is_empty() {
            return;
        }
        self.holds.set(true);
        let mut storage = self.storage.borrow_mut();
        let mut rest = bytes;
        if let SpoolStorage::Buffered { file, buf } = &mut *storage {
            if buf.is_empty() && rest.len() >= SPOOL_CHUNK_BYTES && cadmpeg_core::parallelism() <= 1
            {
                let result = file.write_all(rest);
                self.record(result);
                return;
            }
        }
        while !rest.is_empty() {
            let maybe_space = match &mut *storage {
                SpoolStorage::Buffered { buf, .. } | SpoolStorage::Pipelined { buf, .. } => {
                    if let Some(need) = SPOOL_CHUNK_BYTES.checked_sub(buf.capacity()) {
                        if need > 0 {
                            buf.reserve(need);
                        }
                    }
                    SPOOL_CHUNK_BYTES.checked_sub(buf.len()).filter(|&n| n > 0)
                }
                SpoolStorage::Closed => return,
            };
            let Some(space) = maybe_space else {
                self.flush_chunk(&mut storage);
                if self.failure.borrow().is_some() {
                    return;
                }
                continue;
            };
            let take = rest.len().min(space);
            match &mut *storage {
                SpoolStorage::Buffered { buf, .. } | SpoolStorage::Pipelined { buf, .. } => {
                    buf.extend_from_slice(&rest[..take]);
                }
                SpoolStorage::Closed => return,
            }
            rest = &rest[take..];
            let full = match &*storage {
                SpoolStorage::Buffered { buf, .. } | SpoolStorage::Pipelined { buf, .. } => {
                    buf.len() >= SPOOL_CHUNK_BYTES
                }
                SpoolStorage::Closed => return,
            };
            if full {
                self.flush_chunk(&mut storage);
                if self.failure.borrow().is_some() {
                    return;
                }
            }
        }
    }

    fn append_shared(&self, chunk: std::sync::Arc<Vec<u8>>) {
        if self.failure.borrow().is_some() || chunk.is_empty() {
            return;
        }
        self.holds.set(true);
        let mut storage = self.storage.borrow_mut();
        if cadmpeg_core::parallelism() <= 1 {
            if let SpoolStorage::Buffered { file, buf } = &mut *storage {
                if !buf.is_empty() {
                    let result = file.write_all(buf);
                    buf.clear();
                    if result.is_err() {
                        self.record(result);
                        return;
                    }
                }
                let result = file.write_all(&chunk);
                self.record(result);
                return;
            }
        }
        // Promote buffered storage to SpoolWriter at parallelism > 1 so writes
        // overlap digest compression and formatting without copying.
        if matches!(&*storage, SpoolStorage::Buffered { .. }) {
            let SpoolStorage::Buffered { mut file, buf } =
                std::mem::replace(&mut *storage, SpoolStorage::Closed)
            else {
                return;
            };
            if !buf.is_empty() {
                if let Err(err) = file.write_all(&buf) {
                    self.record(Err(err));
                    return;
                }
            }
            match SpoolWriter::start(file) {
                Ok(writer) => {
                    *storage = SpoolStorage::Pipelined {
                        writer,
                        buf: Vec::new(),
                    };
                }
                Err(err) => {
                    self.record(Err(err));
                    return;
                }
            }
        } else if matches!(&*storage, SpoolStorage::Pipelined { buf, .. } if !buf.is_empty()) {
            self.flush_chunk(&mut storage);
            if self.failure.borrow().is_some() {
                return;
            }
        }
        if let SpoolStorage::Pipelined { writer, .. } = &mut *storage {
            if writer
                .tx
                .as_ref()
                .is_none_or(|tx| tx.send(SpoolChunk::Shared(chunk)).is_err())
            {
                let err = writer
                    .finish()
                    .err()
                    .unwrap_or_else(|| io::Error::other("spool writer closed"));
                self.record(Err(err));
                *storage = SpoolStorage::Closed;
            }
        }
    }
}

fn parent_dir(output: &Path) -> &Path {
    output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Stage each output of an export plan at its path ([`output_paths`]) and
/// return the report with each file written, in the plan's output order.
/// The files are not written as one transaction: where a write fails, the
/// error names the files written before it. A plan that wrote its payload
/// to `spool` ([`ExportPlan::spooled`]) persists the spool at `output`.
pub(super) fn write_plan_atomic(
    output: &Path,
    plan: ExportPlan,
    spool: Option<PayloadSpool>,
) -> Result<(ExportReport, Vec<WrittenFile>)> {
    let entities: Vec<usize> = plan.censuses().iter().map(EntityCensus::total).collect();
    if let Some(sha256) = plan.spooled().cloned() {
        let spool = spool.ok_or_else(|| {
            anyhow!(
                "the plan for {} wrote its payload to a spool the write does not hold",
                output.display()
            )
        })?;
        spool.persist(output)?;
        let report = plan.write_to(&mut io::sink())?;
        let written = WrittenFile {
            path: output.to_owned(),
            entities: entities.first().copied().unwrap_or_default(),
            sha256,
        };
        return Ok((report, vec![written]));
    }
    if output_paths(output, plan.outputs()) != [output] {
        let mut written = Vec::new();
        let result = plan.write_each(|planned, bytes| {
            let path = output_path(output, planned);
            write_bytes_atomic(&path, bytes).map_err(io::Error::other)?;
            written.push(WrittenFile {
                path,
                entities: entities.get(written.len()).copied().unwrap_or_default(),
                sha256: Sha256Digest::from_bytes(Sha256::digest(bytes).into()),
            });
            Ok(())
        });
        let report = result.with_context(|| {
            let paths: Vec<String> = written
                .iter()
                .map(|file| file.path.display().to_string())
                .collect();
            format!(
                "writing the outputs of {}; written before the failure: [{}]",
                output.display(),
                paths.join(", ")
            )
        })?;
        return Ok((report, written));
    }
    let parent = parent_dir(output);
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("creating temporary output in {}", parent.display()))?;
    let (report, sha256) = if cadmpeg_core::parallelism() > 1 {
        write_plan_pipelined(output, &mut temporary, plan)?
    } else {
        let mut sink = TempFileWriter {
            file: &mut temporary,
            hasher: Sha256::new(),
        };
        let mut writer = BufWriter::with_capacity(1 << 20, &mut sink);
        let report = plan
            .write_to(&mut writer)
            .with_context(|| format!("writing temporary output for {}", output.display()))?;
        writer
            .flush()
            .with_context(|| format!("flushing temporary output for {}", output.display()))?;
        drop(writer);
        (report, sink.finish())
    };
    temporary
        .persist(output)
        .map_err(|error| error.error)
        .with_context(|| format!("persisting temporary output to {}", output.display()))?;
    let written = WrittenFile {
        path: output.to_owned(),
        entities: entities.first().copied().unwrap_or_default(),
        sha256,
    };
    Ok((report, vec![written]))
}

/// Persist or remove the decode-fidelity sidecar beside a CADIR file.
///
/// A decoded origin causes a second atomic rename after the CADIR write.
/// The pair is not transactional; see the module docs. A neutral origin
/// removes a stale sidecar.
/// The sidecar holds `annotations`, the plan's annotations of the written
/// document, which a CADIR plan states for every document with a decode
/// origin.
pub(super) fn persist_decode_sidecar(
    cadir_path: &Path,
    cadir_sha256: &Sha256Digest,
    origin: &LoadOrigin,
    annotations: Option<&cadmpeg_ir::Annotations>,
) -> Result<SidecarPersistOutcome> {
    let Some(path) = decode_sidecar_path(cadir_path) else {
        return Err(anyhow!(
            "{} names no file, so it has no decode sidecar",
            cadir_path.display()
        ));
    };
    match origin {
        LoadOrigin::Decoded {
            report, fidelity, ..
        }
        | LoadOrigin::Read { report, fidelity } => {
            write_decode_sidecar(
                cadir_path,
                &path,
                cadir_sha256,
                report,
                fidelity,
                annotations,
            )?;
        }
        LoadOrigin::Restored { report, fidelity } => {
            write_decode_sidecar(
                cadir_path,
                &path,
                cadir_sha256,
                report,
                fidelity,
                annotations,
            )?;
        }
        LoadOrigin::Neutral if path.exists() => {
            std::fs::remove_file(&path)
                .with_context(|| format!("removing stale decode sidecar {}", path.display()))?;
            return Ok(SidecarPersistOutcome::RemovedStale(path));
        }
        LoadOrigin::Neutral => return Ok(SidecarPersistOutcome::Absent),
    }
    Ok(SidecarPersistOutcome::Wrote(path))
}

/// Pipelines writes to a temporary file through [`SpoolWriter`] so buffered
/// filesystem I/O overlaps parallel JSON rendering.
struct PipelinedFileWriter {
    writer: Option<SpoolWriter>,
    buf: Vec<u8>,
}

impl PipelinedFileWriter {
    fn start(file: tempfile::NamedTempFile) -> io::Result<Self> {
        let writer = SpoolWriter::start(file)?;
        Ok(Self {
            writer: Some(writer),
            buf: Vec::with_capacity(SPOOL_CHUNK_BYTES),
        })
    }

    fn flush_chunk(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let Some(writer) = self.writer.as_mut() else {
            return Err(io::Error::other("spool writer closed"));
        };
        let next = writer
            .recycle
            .try_recv()
            .unwrap_or_else(|_| Vec::with_capacity(SPOOL_CHUNK_BYTES));
        let full = std::mem::replace(&mut self.buf, next);
        if writer
            .tx
            .as_ref()
            .is_none_or(|tx| tx.send(SpoolChunk::Owned(full)).is_err())
        {
            let err = writer
                .finish()
                .err()
                .unwrap_or_else(|| io::Error::other("spool writer closed"));
            self.writer = None;
            return Err(err);
        }
        Ok(())
    }

    fn finish(mut self) -> io::Result<tempfile::NamedTempFile> {
        if !self.buf.is_empty() {
            self.flush_chunk()?;
        }
        let Some(mut writer) = self.writer.take() else {
            return Err(io::Error::other("spool writer closed"));
        };
        writer.finish()
    }
}

impl Write for PipelinedFileWriter {
    fn write(&mut self, mut bytes: &[u8]) -> io::Result<usize> {
        let total = bytes.len();
        while !bytes.is_empty() {
            let Some(space) = SPOOL_CHUNK_BYTES
                .checked_sub(self.buf.len())
                .filter(|&n| n > 0)
            else {
                self.flush_chunk()?;
                continue;
            };
            let take = bytes.len().min(space);
            self.buf.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.buf.len() >= SPOOL_CHUNK_BYTES {
                self.flush_chunk()?;
            }
        }
        Ok(total)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_chunk()
    }
}

/// Writes atomically to `path` the sidecar that binds `report` and
/// `fidelity`, with `annotations` in place of its own, to the CADIR file
/// `cadir_path` whose SHA-256 is `cadir_sha256`.
fn write_decode_sidecar<R: serde::Serialize + ?Sized>(
    cadir_path: &Path,
    path: &Path,
    cadir_sha256: &Sha256Digest,
    report: &R,
    fidelity: &cadmpeg_ir::SourceFidelity,
    annotations: Option<&cadmpeg_ir::Annotations>,
) -> Result<()> {
    let Some(annotations) = annotations else {
        return Err(anyhow!(
            "the CADIR plan for {} states no annotations of the written document",
            cadir_path.display()
        ));
    };
    let parent = parent_dir(path);
    let temporary = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("creating temporary output in {}", parent.display()))?;
    let temporary = if cadmpeg_core::parallelism() > 1 {
        let mut writer = PipelinedFileWriter::start(temporary)
            .with_context(|| format!("starting sidecar writer for {}", path.display()))?;
        DecodeSidecar::write_bound(&mut writer, cadir_sha256, report, fidelity, annotations)
            .with_context(|| format!("writing decode sidecar {}", path.display()))?;
        writer
            .write_all(b"\n")
            .with_context(|| format!("writing decode sidecar {}", path.display()))?;
        writer
            .finish()
            .with_context(|| format!("flushing decode sidecar {}", path.display()))?
    } else {
        let mut writer = BufWriter::with_capacity(2 << 20, temporary);
        DecodeSidecar::write_bound(&mut writer, cadir_sha256, report, fidelity, annotations)
            .with_context(|| format!("writing decode sidecar {}", path.display()))?;
        writer
            .write_all(b"\n")
            .with_context(|| format!("writing decode sidecar {}", path.display()))?;
        writer
            .into_inner()
            .map_err(io::IntoInnerError::into_error)
            .with_context(|| format!("flushing decode sidecar {}", path.display()))?
    };
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("persisting temporary output to {}", path.display()))?;
    Ok(())
}

/// Result of attempting to keep a CADIR sidecar in sync with its document.
#[derive(Debug)]
pub(crate) enum SidecarPersistOutcome {
    /// Sidecar written beside the CADIR file.
    Wrote(PathBuf),
    /// Stale sidecar removed because the CADIR has no decode origin.
    RemovedStale(PathBuf),
    /// No sidecar present and none required.
    Absent,
}

struct TempFileWriter<'a> {
    file: &'a mut tempfile::NamedTempFile,
    hasher: Sha256,
}

impl TempFileWriter<'_> {
    fn finish(self) -> Sha256Digest {
        Sha256Digest::from_bytes(self.hasher.finalize().into())
    }
}

impl Write for TempFileWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        self.hasher.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn write_plan_pipelined(
    output: &Path,
    temporary: &mut tempfile::NamedTempFile,
    plan: ExportPlan,
) -> Result<(ExportReport, Sha256Digest)> {
    const CHUNK_BYTES: usize = 2 << 20;
    const INFLIGHT_CHUNKS: usize = 4;

    struct PipelinedFileSink<'a> {
        file: &'a mut tempfile::NamedTempFile,
        buf: Vec<u8>,
        tx: Option<std::sync::mpsc::SyncSender<Vec<u8>>>,
        recycle: std::sync::mpsc::Receiver<Vec<u8>>,
    }

    impl PipelinedFileSink<'_> {
        fn send_buf(&mut self) {
            if self.buf.is_empty() {
                return;
            }
            if let Some(tx) = &self.tx {
                let next = self
                    .recycle
                    .try_recv()
                    .unwrap_or_else(|_| Vec::with_capacity(CHUNK_BYTES));
                let full = std::mem::replace(&mut self.buf, next);
                if tx.send(full).is_err() {
                    self.tx = None;
                }
            }
        }
    }

    impl Write for PipelinedFileSink<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let slice = &bytes[..bytes.len().min(CHUNK_BYTES)];
            let written = self.file.write(slice)?;
            if self.tx.is_some() {
                let mut rest = &slice[..written];
                while !rest.is_empty() {
                    let Some(space) = CHUNK_BYTES.checked_sub(self.buf.len()) else {
                        self.send_buf();
                        continue;
                    };
                    if space == 0 {
                        self.send_buf();
                        continue;
                    }
                    let take = rest.len().min(space);
                    self.buf.extend_from_slice(&rest[..take]);
                    rest = &rest[take..];
                    if self.buf.len() >= CHUNK_BYTES {
                        self.send_buf();
                    }
                }
            }
            Ok(written)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.file.flush()
        }
    }

    let (data_tx, data_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(INFLIGHT_CHUNKS);
    let (recycle_tx, recycle_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(INFLIGHT_CHUNKS);

    std::thread::scope(|scope| {
        let hasher = scope.spawn(move || {
            let mut hasher = Sha256::new();
            while let Ok(mut chunk) = data_rx.recv() {
                hasher.update(&chunk);
                chunk.clear();
                if let Err(err) = recycle_tx.try_send(chunk) {
                    drop(err);
                }
            }
            Sha256Digest::from_bytes(hasher.finalize().into())
        });

        let mut sink = PipelinedFileSink {
            file: temporary,
            buf: Vec::with_capacity(CHUNK_BYTES),
            tx: Some(data_tx),
            recycle: recycle_rx,
        };
        let mut writer = BufWriter::with_capacity(CHUNK_BYTES, &mut sink);
        let report = plan
            .write_to(&mut writer)
            .with_context(|| format!("writing temporary output for {}", output.display()))?;
        writer
            .flush()
            .with_context(|| format!("flushing temporary output for {}", output.display()))?;
        drop(writer);
        sink.send_buf();
        drop(sink.tx.take());
        let sha256 = hasher.join().map_err(|_| {
            anyhow!(
                "digest worker thread panicked while writing {}",
                output.display()
            )
        })?;
        Ok((report, sha256))
    })
}

#[cfg(test)]
#[allow(clippy::default_trait_access)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::CodecError;
    use std::fs::File;
    #[cfg(feature = "nx")]
    use std::io::Cursor;
    use std::path::Path;

    use super::{
        check_distinct_output_paths, check_output_path, check_plan_outputs, load_matching_sidecar,
        read_bounded_text, FileDestination, OptionalFileDestination, OutputDestinations,
        ReportDestination, SidecarLoad,
    };
    #[cfg(feature = "nx")]
    use cadmpeg_core::decode::InspectOptions;
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::source_fidelity::sidecar_stale_kind;
    use cadmpeg_ir::{decode_sidecar_path, DecodeSidecar};
    use cadmpeg_ir::{report::decode::DecodeReport, CadIr, SourceFidelity};
    use cadmpeg_registry::DETECTION_PREFIX_LEN;
    #[cfg(feature = "nx")]
    use cadmpeg_registry::{
        resolve_and_inspect_with, InputCatalog, InspectError, Inspected, ResolveSourceError,
        Selection,
    };
    #[cfg(feature = "nx")]
    use cadmpeg_test_support::bytes::{put_u16, put_u32};

    fn read_detection_input(
        path: &Path,
        prefix_len: usize,
        max_bytes: u64,
    ) -> Result<Vec<u8>, CodecError> {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::default();
        policy.limits.max_input_bytes = max_bytes;
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let mut file = File::open(path)?;
        let result =
            cadmpeg_container::compound::read_detection_prefix(&ctx, &mut file, prefix_len);
        ctx.finish_session()?;
        result
    }

    /// A plan of `input.cadir.json` that writes `assembly.sldprt`, the
    /// destination, and the further outputs `others` beside it.
    fn plan_paths(dir: &Path, others: &[&str]) -> (std::path::PathBuf, Vec<std::path::PathBuf>) {
        let input = dir.join("input.cadir.json");
        std::fs::write(&input, b"{}").unwrap();
        let mut paths = vec![dir.join("assembly.sldprt")];
        paths.extend(others.iter().map(|name| dir.join(name)));
        (input, paths)
    }

    fn destination(dir: &Path, overwrite: bool) -> FileDestination {
        FileDestination {
            path: dir.join("assembly.sldprt"),
            overwrite,
        }
    }

    #[test]
    fn a_failed_streamed_write_keeps_the_existing_output() {
        let dir = tempfile::tempdir().unwrap();
        let (input, _) = plan_paths(dir.path(), &[]);
        let output = destination(dir.path(), true);
        std::fs::write(&output.path, b"kept").unwrap();
        let error = output
            .write_with(&input, |writer| {
                writer.write_all(b"partial")?;
                Err(anyhow::anyhow!("renderer failed"))
            })
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("renderer failed"),
            "{error:#}"
        );
        assert_eq!(std::fs::read(&output.path).unwrap(), b"kept");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);

        output
            .write_with(&input, |writer| Ok(writer.write_all(b"written")?))
            .unwrap();
        assert_eq!(std::fs::read(&output.path).unwrap(), b"written");
    }

    #[test]
    fn an_existing_further_output_is_refused_without_force() {
        let dir = tempfile::tempdir().unwrap();
        let (input, paths) = plan_paths(dir.path(), &["part.sldprt"]);
        std::fs::write(&paths[1], b"kept").unwrap();
        let error =
            check_plan_outputs(&input, &destination(dir.path(), false), None, &paths).unwrap_err();
        assert!(error.to_string().contains("pass --force"), "{error}");
        check_plan_outputs(&input, &destination(dir.path(), true), None, &paths).unwrap();
    }

    #[test]
    fn a_further_output_at_the_input_path_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (input, paths) = plan_paths(dir.path(), &["input.cadir.json"]);
        let error =
            check_plan_outputs(&input, &destination(dir.path(), true), None, &paths).unwrap_err();
        assert!(
            error.to_string().contains("refusing to overwrite input"),
            "{error}"
        );
    }

    #[test]
    fn two_outputs_at_one_path_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (input, paths) = plan_paths(dir.path(), &["part.sldprt", "part.sldprt"]);
        let error =
            check_plan_outputs(&input, &destination(dir.path(), false), None, &paths).unwrap_err();
        assert!(
            error.to_string().contains("resolve to the same path"),
            "{error}"
        );
    }

    #[test]
    fn a_further_output_at_the_report_path_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (input, paths) = plan_paths(dir.path(), &["part.sldprt"]);
        let report = FileDestination {
            path: dir.path().join("part.sldprt"),
            overwrite: false,
        };
        let error = check_plan_outputs(
            &input,
            &destination(dir.path(), false),
            Some(&report),
            &paths,
        )
        .unwrap_err();
        assert!(error.to_string().contains("command report"), "{error}");
    }

    #[test]
    fn a_dash_path_is_one_file_path() {
        let error = check_distinct_output_paths(
            Path::new("-"),
            "CAD output",
            Path::new("-"),
            "command report",
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("resolve to the same path"),
            "{error}"
        );
        check_distinct_output_paths(
            Path::new("out.cadir.json"),
            "CAD output",
            Path::new("report.json"),
            "command report",
        )
        .unwrap();
    }

    #[test]
    fn a_dash_is_standard_output_for_the_output_and_the_report() {
        use clap::Parser;
        let crate::Command::Convert {
            write: crate::WriteArgs { destinations, .. },
            ..
        } = crate::Cli::try_parse_from([
            "cadmpeg",
            "convert",
            "input.step",
            "-o",
            "-",
            "--report",
            "-",
        ])
        .unwrap()
        .command
        else {
            panic!("expected convert");
        };
        assert_eq!(
            destinations.destination,
            crate::application::transcoder::DestinationPolicy::Stdout {
                allow_binary: false
            }
        );
        assert_eq!(destinations.report, Some(ReportDestination::Stdout));

        let crate::Command::Check { report, .. } =
            crate::Cli::try_parse_from(["cadmpeg", "check", "input.step", "--report", "-"])
                .unwrap()
                .command
        else {
            panic!("expected check");
        };
        assert_eq!(report.0, Some(ReportDestination::Stdout));
    }

    #[test]
    fn clap_pairs_each_output_with_the_shared_force_flag() {
        use clap::Parser;
        for command in ["inspect", "check", "diff", "measure"] {
            let mut args = vec!["cadmpeg", command, "input.step"];
            if command == "diff" {
                args.push("other.step");
            }
            args.extend(["--report", "report.json", "--force"]);
            let report = match crate::Cli::try_parse_from(args).unwrap().command {
                crate::Command::Inspect(crate::inspect::InspectArgs::Summary(args)) => args.report,
                crate::Command::Check { report, .. }
                | crate::Command::Diff { report, .. }
                | crate::Command::Measure { report, .. } => report,
                _ => panic!("expected a report command"),
            };
            assert_eq!(
                report.0,
                Some(ReportDestination::File(FileDestination {
                    path: "report.json".into(),
                    overwrite: true
                }))
            );
            let mut output = vec!["cadmpeg", command, "input.step"];
            if command == "diff" {
                output.push("other.step");
            }
            output.extend(["-o", "report.json"]);
            assert!(
                crate::Cli::try_parse_from(output).is_err(),
                "{command} takes no -o"
            );
        }
        for command in ["dump", "convert"] {
            let destinations = match crate::Cli::try_parse_from([
                "cadmpeg",
                command,
                "input.step",
                "-o",
                "output.step",
                "--report",
                "report.json",
                "--force",
            ])
            .unwrap()
            .command
            {
                crate::Command::Dump { destinations, .. } => destinations,
                crate::Command::Convert {
                    write: crate::WriteArgs { destinations, .. },
                    ..
                } => {
                    let crate::application::transcoder::DestinationPolicy::File(file) =
                        destinations.destination
                    else {
                        panic!("expected file output");
                    };
                    OutputDestinations {
                        output: OptionalFileDestination(Some(file)),
                        report: destinations.report,
                    }
                }
                _ => panic!("expected a writing command"),
            };
            assert_eq!(
                destinations.output.0,
                Some(FileDestination {
                    path: "output.step".into(),
                    overwrite: true
                })
            );
            assert_eq!(
                destinations.report,
                Some(ReportDestination::File(FileDestination {
                    path: "report.json".into(),
                    overwrite: true
                }))
            );
        }
    }

    #[test]
    fn output_preflight_leaves_a_missing_source_for_the_loader() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.cadir.json");
        let output = directory.path().join("part.step");

        check_output_path(&missing, &output, false)
            .expect("a missing source cannot alias an existing input file");
    }

    #[cfg(unix)]
    #[test]
    fn output_preflight_allows_a_hard_link_and_the_rename_keeps_the_source_bytes() {
        use std::os::unix::fs::MetadataExt;

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.bin");
        let alias = directory.path().join("alias.bin");
        std::fs::write(&source, b"source").unwrap();
        std::fs::hard_link(&source, &alias).unwrap();
        let source_inode = std::fs::metadata(&source).unwrap().ino();

        let destination = FileDestination {
            path: alias.clone(),
            overwrite: true,
        };
        destination.write(&source, b"output").unwrap();

        assert_eq!(std::fs::read(&source).unwrap(), b"source");
        assert_eq!(std::fs::read(&alias).unwrap(), b"output");
        assert_eq!(std::fs::metadata(&source).unwrap().ino(), source_inode);
        assert_ne!(std::fs::metadata(&alias).unwrap().ino(), source_inode);
    }

    #[test]
    fn output_preflight_still_rejects_the_existing_source_path() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("part.step");
        std::fs::write(&source, b"source").unwrap();

        let error = check_output_path(&source, &source, true).unwrap_err();
        assert!(error.to_string().contains("refusing to overwrite input"));
    }

    #[test]
    fn sidecar_streams_a_large_retained_image_as_one_padded_string() {
        use cadmpeg_ir::hash::digest::Sha256Digest;
        use cadmpeg_ir::ids::UnknownId;
        use cadmpeg_ir::RetainedSourceRecord;

        let directory = tempfile::tempdir().unwrap();
        let cadir = directory.path().join("part.cadir.json");
        let path = decode_sidecar_path(&cadir).unwrap();
        let data: Vec<_> = (0..=255u8).cycle().take((3 << 20) + 1).collect();
        let mut fidelity = SourceFidelity::new(Sha256Digest::digest(&data));
        let id = UnknownId::mint("test:source:image#0").unwrap();
        fidelity
            .insert_retained_record(id.clone(), RetainedSourceRecord::whole("", data))
            .unwrap();
        let digest = Sha256Digest::digest(b"document");
        super::write_decode_sidecar(
            &cadir,
            &path,
            &digest,
            &cadmpeg_core::json!({}),
            &fidelity,
            Some(&cadmpeg_ir::Annotations::default()),
        )
        .unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        assert!(text.ends_with("}\n"));
        let (read, _) = DecodeSidecar::read(&text).unwrap();
        assert_eq!(read.ir_sha256, digest);
        assert_eq!(
            read.fidelity.unwrap().retained_record(id.as_str()),
            fidelity.retained_record(id.as_str())
        );
    }

    #[test]
    fn matching_sidecar_loads_and_a_mismatch_is_stale() {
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
            decode_sidecar_path(&path).unwrap(),
            sidecar.to_canonical_json().unwrap(),
        )
        .unwrap();

        let loaded = load_matching_sidecar(&path, text.as_bytes(), 1024 * 1024).unwrap();
        assert!(matches!(loaded, SidecarLoad::Matching(..)));

        std::fs::write(&path, format!("{text}\n")).unwrap();
        let loaded =
            load_matching_sidecar(&path, format!("{text}\n").as_bytes(), 1024 * 1024).unwrap();
        let SidecarLoad::Stale(loss) = loaded else {
            panic!("a sidecar of other bytes is stale, got {loaded:?}");
        };
        assert_eq!(loss.code, sidecar_stale_kind());
        assert_eq!(loss.severity, Severity::Warning);
        assert!(loss.message.contains("does not describe the bytes of"));
    }

    #[test]
    fn a_sidecar_that_does_not_parse_is_ignored_as_stale() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("part.cadir.json");
        let text = CadIr::empty().to_canonical_json().unwrap();
        std::fs::write(&path, &text).unwrap();
        std::fs::write(decode_sidecar_path(&path).unwrap(), "{\"edited\": true}").unwrap();
        let loaded = load_matching_sidecar(&path, text.as_bytes(), 1024 * 1024).unwrap();
        let SidecarLoad::Stale(loss) = loaded else {
            panic!("an unparsable sidecar is stale, got {loaded:?}");
        };
        assert_eq!(loss.code, sidecar_stale_kind());
        assert!(loss.message.contains("does not parse"));
    }

    #[test]
    fn text_reader_refuses_input_above_the_configured_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("large.json");
        std::fs::write(&path, "12345").unwrap();
        let error = read_bounded_text(&path, 4).unwrap_err();
        assert!(
            matches!(error, CodecError::ResourceLimit(limit) if limit.dimension == cadmpeg_core::decode::ResourceDimension::InputBytes && limit.limit == 4)
        );
    }

    #[test]
    fn compound_detection_probes_beyond_a_short_prefix() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("part.prt");
        let mut bytes = vec![0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
        bytes.extend(std::iter::repeat_n(0x5a, 128));
        std::fs::write(&path, &bytes).unwrap();

        let detected = read_detection_input(&path, 8, 1024).unwrap();
        assert_eq!(detected, bytes);
    }

    #[test]
    fn non_compound_detection_under_a_small_limit_returns_a_prefix() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("part.igs");
        std::fs::write(&path, vec![b'x'; 1024]).unwrap();

        let detected = read_detection_input(&path, DETECTION_PREFIX_LEN, 16)
            .expect("a non-CFB detection prefix respects the limit without refusing the file");

        assert_eq!(detected, vec![b'x'; 16]);
    }

    #[cfg(feature = "nx")]
    #[test]
    fn identify_and_cli_detection_reach_remote_compound_directory_evidence() {
        let bytes = cfb_with_remote_ug_part_directory();
        assert!(bytes.len() > DETECTION_PREFIX_LEN);

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("remote-directory.prt");
        std::fs::write(&path, &bytes).unwrap();
        let cli_prefix = read_detection_input(
            &path,
            DETECTION_PREFIX_LEN,
            cadmpeg_core::decode::u64_from_index(bytes.len()),
        )
        .unwrap();
        assert_eq!(cli_prefix, bytes);

        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&cli_prefix, &arena, &DecodePolicy::default())
                .expect("root");
        let catalog = InputCatalog::with_builtins();
        let cli_candidates = catalog
            .candidates(&ctx, root)
            .expect("candidates")
            .into_iter()
            .map(|(codec, confidence)| (codec.id(), confidence))
            .collect::<Vec<_>>();
        let mut source = Cursor::new(bytes);
        let catalog = InputCatalog::with_builtins();
        let library_candidates =
            match resolve_and_inspect_with(&catalog, &mut source, None, &InspectOptions::default())
            {
                Ok(Inspected {
                    format, selection, ..
                })
                | Err(InspectError::Codec {
                    format, selection, ..
                }) => {
                    let Selection::Detected { confidence } = selection else {
                        panic!("unforced inspection must use content detection");
                    };
                    vec![(format, confidence)]
                }
                Err(InspectError::Unresolved(ResolveSourceError::Ambiguous(tie))) => tie
                    .candidates()
                    .iter()
                    .map(|format| (*format, tie.confidence()))
                    .collect(),
                Err(InspectError::Unrecognized | InspectError::Cadir) => Vec::new(),
                Err(error) => panic!("library detection failed: {error}"),
            };

        assert!(cli_candidates
            .iter()
            .any(|(format, _)| *format == cadmpeg_ir::format_id!("nx")));
        assert_eq!(library_candidates, cli_candidates);
    }

    #[cfg(feature = "nx")]
    fn cfb_with_remote_ug_part_directory() -> Vec<u8> {
        const SECTOR: usize = 512;
        const DIRECTORY_SECTOR: usize = 256;
        const END: u32 = 0xffff_fffe;
        const FREE: u32 = 0xffff_ffff;
        const FAT: u32 = 0xffff_fffd;
        let mut file = vec![0; SECTOR * (DIRECTORY_SECTOR + 2)];
        file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
        put_u16(&mut file, 24, 0x003e);
        put_u16(&mut file, 26, 3);
        put_u16(&mut file, 28, 0xfffe);
        put_u16(&mut file, 30, 9);
        put_u16(&mut file, 32, 6);
        put_u32(&mut file, 44, 3);
        put_u32(
            &mut file,
            48,
            u32::try_from(DIRECTORY_SECTOR).expect("test directory sector fits u32"),
        );
        put_u32(&mut file, 56, 4096);
        put_u32(&mut file, 60, END);
        put_u32(&mut file, 68, END);
        for index in 0..109 {
            put_u32(&mut file, 76 + index * 4, FREE);
        }
        for index in 0..3 {
            put_u32(
                &mut file,
                76 + index * 4,
                u32::try_from(index).expect("test FAT index fits u32"),
            );
            file[SECTOR * (index + 1)..SECTOR * (index + 2)].fill(0xff);
            put_u32(&mut file, SECTOR + index * 4, FAT);
        }
        put_u32(&mut file, SECTOR * 3 + (DIRECTORY_SECTOR - 256) * 4, END);

        let directory = SECTOR * (DIRECTORY_SECTOR + 1);
        directory_entry(
            &mut file[directory..directory + SECTOR],
            0,
            "Root Entry",
            5,
            FREE,
            1,
        );
        directory_entry(
            &mut file[directory..directory + SECTOR],
            1,
            "UG_PART",
            1,
            FREE,
            2,
        );
        directory_entry(
            &mut file[directory..directory + SECTOR],
            2,
            "UG_PART",
            2,
            END,
            FREE,
        );
        file
    }

    #[cfg(feature = "nx")]
    fn directory_entry(
        directory: &mut [u8],
        index: usize,
        name: &str,
        kind: u8,
        start: u32,
        child: u32,
    ) {
        const FREE: u32 = 0xffff_ffff;
        let entry = &mut directory[index * 128..(index + 1) * 128];
        let mut encoded = name.encode_utf16().collect::<Vec<_>>();
        encoded.push(0);
        for (offset, word) in encoded.iter().enumerate() {
            put_u16(entry, offset * 2, *word);
        }
        put_u16(
            entry,
            64,
            u16::try_from(encoded.len() * 2).expect("test name length fits u16"),
        );
        entry[66] = kind;
        entry[67] = 1;
        put_u32(entry, 68, FREE);
        put_u32(entry, 72, FREE);
        put_u32(entry, 76, child);
        put_u32(entry, 116, start);
    }
}
