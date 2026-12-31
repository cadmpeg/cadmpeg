// SPDX-License-Identifier: Apache-2.0
//! CADIR-plus-sidecar persistence for the CLI.
//!
//! CADIR and its decode-fidelity sidecar are written as two separate atomic
//! renames. Those renames are not transactional: a crash between them can leave
//! a stale sidecar beside a newer CADIR. Digest verification on the next load
//! is what saves the caller, not a transactional pair: a sidecar that does not
//! describe the CADIR bytes is ignored with `sidecar.stale`, and the document
//! loads without it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimits, Spool,
};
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDestination {
    pub(crate) path: PathBuf,
    pub(crate) overwrite: bool,
}

impl FileDestination {
    #[must_use]
    pub(crate) const fn new(path: PathBuf, overwrite: bool) -> Self {
        Self { path, overwrite }
    }

    pub(crate) fn check(&self, input: &Path) -> Result<()> {
        check_output_path(input, &self.path, self.overwrite)
    }

    pub(crate) fn write(&self, input: &Path, bytes: &[u8]) -> Result<()> {
        self.write_with(input, |writer| Ok(writer.write_all(bytes)?))
    }

    pub(crate) fn write_with(
        &self,
        input: &Path,
        write: impl FnOnce(&mut dyn Write) -> Result<()>,
    ) -> Result<()> {
        self.check(input)?;
        write_atomic(&self.path, write)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReportDestination {
    Stdout,
    File(FileDestination),
}

impl ReportDestination {
    pub(crate) fn from_file(file: FileDestination) -> Self {
        if file.path == Path::new("-") {
            Self::Stdout
        } else {
            Self::File(file)
        }
    }

    #[must_use]
    pub(crate) const fn file(&self) -> Option<&FileDestination> {
        match self {
            Self::Stdout => None,
            Self::File(file) => Some(file),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OptionalFileDestination(pub Option<FileDestination>);

pub(crate) fn bool_flag(id: &'static str, long: &'static str, help: &'static str) -> clap::Arg {
    clap::Arg::new(id)
        .long(long)
        .help(help)
        .action(clap::ArgAction::SetTrue)
}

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
            .arg(bool_flag(
                "force",
                "force",
                "Replace an existing output or report file",
            ))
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

fn report_arg(help: &'static str) -> clap::Arg {
    clap::Arg::new("report")
        .long("report")
        .value_name("FILE")
        .help(help)
        .value_parser(clap::value_parser!(PathBuf))
}

#[derive(Debug)]
pub(crate) struct OutputDestinations {
    pub(crate) output: OptionalFileDestination,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportFile(pub(crate) Option<ReportDestination>);

impl clap::Args for ReportFile {
    fn augment_args(command: clap::Command) -> clap::Command {
        command
            .arg(report_arg("Write the JSON command report to this file"))
            .arg(bool_flag(
                "force",
                "force",
                "Replace an existing report file",
            ))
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

pub(crate) fn read_error(path: &Path, error: CodecError) -> anyhow::Error {
    match error {
        CodecError::Io(error) => {
            anyhow::Error::new(error).context(format!("reading {}", path.display()))
        }
        error => anyhow::Error::new(error),
    }
}

/// Reads the whole file, and stops at the input ceiling of `limits`.
pub(crate) fn read_bounded(path: &Path, limits: ResourceLimits) -> Result<Vec<u8>, CodecError> {
    let mut file = File::open(path)?;
    let arena = DecodeArena::new();
    let policy = DecodePolicy { limits };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let mut bytes = Vec::new();
    ctx.complete_input(&mut file, &mut bytes)?;
    ctx.finish_session()?;
    Ok(bytes)
}

pub(crate) fn hash_file(path: &Path) -> Result<Sha256Digest> {
    struct HashWriter<'a>(&'a mut Sha256);
    impl Write for HashWriter<'_> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.update(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut HashWriter(&mut hasher))
        .with_context(|| format!("hashing {}", path.display()))?;
    Ok(Sha256Digest::from_bytes(hasher.finalize().into()))
}

pub(crate) fn read_bounded_text(path: &Path, max_bytes: u64) -> Result<String, CodecError> {
    let limits = ResourceLimits {
        max_input_bytes: max_bytes,
        ..ResourceLimits::default()
    };
    String::from_utf8(read_bounded(path, limits)?)
        .map_err(|_| CodecError::Malformed("input is not UTF-8".into()))
}

#[derive(Debug)]
pub(crate) enum SidecarLoad {
    Absent,
    Matching(Box<DecodeSidecar>, Vec<LossNote>),
    Stale(Box<LossNote>),
}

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
        SidecarLoad::Stale(Box::new(
            LossNote::new(
                sidecar_stale_kind(),
                format!("decode sidecar {} is ignored: {reason}", path.display()),
            )
            .with_severity(Severity::Warning),
        ))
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

fn check_output_path(input: &Path, output: &Path, force: bool) -> Result<()> {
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

pub(crate) fn check_plan_outputs(
    input: &Path,
    destination: &FileDestination,
    report: Option<&FileDestination>,
    paths: &[PathBuf],
) -> Result<()> {
    let mut seen = std::collections::HashMap::new();
    let mut report_path = None;
    for path in paths {
        // The write makes the folder of a companion, which then has no file.
        let folder = parent_dir(path);
        let held = path == &destination.path || folder.exists();
        if held && !folder.is_dir() {
            bail!(
                "{} is no folder and cannot hold {}",
                folder.display(),
                path.display()
            );
        }
        if held && path != &destination.path {
            check_output_path(input, path, destination.overwrite)?;
        }
        if paths.len() > 1 || report.is_some() {
            let absolute = if held {
                absolute_output_path(path)?
            } else {
                path.clone()
            };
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
                if !held && report_path == Some(absolute_output_path(folder)?) {
                    bail!(
                        "the command report and the folder of {} resolve to the same path {}; choose distinct output paths",
                        path.display(),
                        folder.display()
                    );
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

fn write_bytes_atomic(output: &Path, bytes: &[u8]) -> Result<()> {
    write_atomic(output, |writer| Ok(writer.write_all(bytes)?))
}

fn create_temp(output: &Path) -> Result<tempfile::NamedTempFile> {
    let parent = parent_dir(output);
    tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("creating temporary output in {}", parent.display()))
}

fn persist_temp(temporary: tempfile::NamedTempFile, output: &Path) -> Result<()> {
    temporary
        .persist(output)
        .map_err(|error| error.error)
        .with_context(|| format!("persisting temporary output to {}", output.display()))?;
    Ok(())
}

fn write_atomic(output: &Path, write: impl FnOnce(&mut dyn Write) -> Result<()>) -> Result<()> {
    let temporary = create_temp(output)?;
    let mut buffered = BufWriter::with_capacity(1 << 20, temporary);
    write(&mut buffered)
        .with_context(|| format!("writing temporary output for {}", output.display()))?;
    let temporary = buffered
        .into_inner()
        .map_err(io::IntoInnerError::into_error)
        .with_context(|| format!("writing temporary output for {}", output.display()))?;
    persist_temp(temporary, output)
}

fn write_pipelined<T>(
    output: &Path,
    label: &str,
    capacity: usize,
    hash: bool,
    write: impl FnOnce(&mut dyn Write) -> Result<T>,
) -> Result<(T, Option<Sha256Digest>)> {
    let mut temporary = create_temp(output)?;
    let (value, temporary, sha256) = if cadmpeg_core::parallelism() > 1 {
        let mut writer = SpoolWriter::start(temporary, Vec::new(), hash)
            .with_context(|| format!("starting {label} writer for {}", output.display()))?;
        let value = write(&mut writer)
            .with_context(|| format!("writing {label} for {}", output.display()))?;
        let (temporary, sha256) = writer
            .finish_with_digest()
            .with_context(|| format!("flushing {label} for {}", output.display()))?;
        (value, temporary, sha256)
    } else {
        let mut sink = TempFileWriter {
            file: &mut temporary,
            hasher: hash.then(Sha256::new),
        };
        let mut writer = BufWriter::with_capacity(capacity, &mut sink);
        let value = write(&mut writer)
            .with_context(|| format!("writing {label} for {}", output.display()))?;
        writer
            .flush()
            .with_context(|| format!("flushing {label} for {}", output.display()))?;
        drop(writer);
        let sha256 = sink.finish();
        (value, temporary, sha256)
    };
    persist_temp(temporary, output)?;
    Ok((value, sha256))
}

pub(crate) struct WrittenFile {
    pub(crate) path: PathBuf,
    pub(crate) entities: usize,
    pub(crate) sha256: Sha256Digest,
    /// Whether another written file names this one, such as a mesh.
    pub(crate) companion: bool,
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

type SpoolResult = (tempfile::NamedTempFile, Option<Sha256Digest>);

#[derive(Debug)]
struct SpoolWriter {
    buf: Vec<u8>,
    tx: Option<std::sync::mpsc::SyncSender<SpoolChunk>>,
    recycle: std::sync::mpsc::Receiver<Vec<u8>>,
    handle: Option<std::thread::JoinHandle<io::Result<SpoolResult>>>,
}

impl SpoolWriter {
    fn start(file: tempfile::NamedTempFile, buf: Vec<u8>, hash: bool) -> io::Result<Self> {
        let (data_tx, data_rx) = std::sync::mpsc::sync_channel::<SpoolChunk>(SPOOL_INFLIGHT_CHUNKS);
        let (recycle_tx, recycle_rx) =
            std::sync::mpsc::sync_channel::<Vec<u8>>(SPOOL_INFLIGHT_CHUNKS);
        let handle = std::thread::Builder::new()
            .name("cadmpeg-spool".into())
            .spawn(move || {
                let mut file = file;
                let mut hasher = hash.then(Sha256::new);
                while let Ok(chunk) = data_rx.recv() {
                    let bytes = chunk.as_slice();
                    file.write_all(bytes)?;
                    if let Some(hasher) = &mut hasher {
                        hasher.update(bytes);
                    }
                    if let SpoolChunk::Owned(mut buf) = chunk {
                        buf.clear();
                        if let Err(err) = recycle_tx.try_send(buf) {
                            drop(err);
                        }
                    }
                }
                let sha256 = hasher.map(|h| Sha256Digest::from_bytes(h.finalize().into()));
                Ok((file, sha256))
            })?;
        Ok(Self {
            buf,
            tx: Some(data_tx),
            recycle: recycle_rx,
            handle: Some(handle),
        })
    }

    fn send(&mut self, chunk: SpoolChunk) -> io::Result<()> {
        match &self.tx {
            Some(tx) if tx.send(chunk).is_ok() => Ok(()),
            _ => Err(self.join().err().unwrap_or_else(spool_closed)),
        }
    }

    fn write_shared(&mut self, chunk: std::sync::Arc<Vec<u8>>) -> io::Result<()> {
        self.flush()?;
        self.send(SpoolChunk::Shared(chunk))
    }

    fn finish(self) -> io::Result<tempfile::NamedTempFile> {
        self.finish_with_digest().map(|(file, _)| file)
    }

    fn finish_with_digest(mut self) -> io::Result<SpoolResult> {
        self.flush()?;
        self.join()
    }

    fn join(&mut self) -> io::Result<SpoolResult> {
        drop(self.tx.take());
        self.handle
            .take()
            .ok_or_else(spool_closed)?
            .join()
            .map_err(|_| io::Error::other("spool writer thread panicked"))?
    }
}

impl Write for SpoolWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(space) = SPOOL_CHUNK_BYTES.checked_sub(self.buf.len()) else {
            return Err(io::Error::other("spool buffer exceeded chunk capacity"));
        };
        self.buf.reserve_exact(space);
        let taken = bytes.len().min(space);
        self.buf.extend_from_slice(&bytes[..taken]);
        if taken == space {
            self.flush()?;
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let next = self.recycle.try_recv().unwrap_or_default();
        let full = std::mem::replace(&mut self.buf, next);
        self.send(SpoolChunk::Owned(full))
    }
}

impl Drop for SpoolWriter {
    fn drop(&mut self) {
        drop(self.join());
    }
}

fn spool_closed() -> io::Error {
    io::Error::other("spool writer closed")
}

#[derive(Debug)]
enum SpoolStorage {
    Direct {
        file: tempfile::NamedTempFile,
        buf: Vec<u8>,
    },
    Threaded(SpoolWriter),
    Closed,
}

impl SpoolStorage {
    fn direct(file: tempfile::NamedTempFile) -> Self {
        Self::Direct {
            file,
            buf: Vec::new(),
        }
    }

    fn threaded(&mut self) -> io::Result<&mut SpoolWriter> {
        if matches!(self, Self::Direct { .. }) {
            if let Self::Direct { file, buf } = std::mem::replace(self, Self::Closed) {
                *self = Self::Threaded(SpoolWriter::start(file, buf, false)?);
            }
        }
        match self {
            Self::Threaded(writer) => Ok(writer),
            Self::Direct { .. } | Self::Closed => Err(spool_closed()),
        }
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        if let Self::Direct { file, buf } = self {
            if buf
                .len()
                .checked_add(bytes.len())
                .is_some_and(|total| total < SPOOL_CHUNK_BYTES)
            {
                if let Some(space) = SPOOL_CHUNK_BYTES.checked_sub(buf.len()) {
                    buf.reserve_exact(space);
                    buf.extend_from_slice(bytes);
                    return Ok(());
                }
            }
            if cadmpeg_core::parallelism() <= 1 {
                return write_through(file, buf, bytes);
            }
        }
        self.threaded()?.write_all(bytes)
    }

    fn append_shared(&mut self, chunk: std::sync::Arc<Vec<u8>>) -> io::Result<()> {
        match self {
            Self::Direct { file, buf } if cadmpeg_core::parallelism() <= 1 => {
                write_through(file, buf, &chunk)
            }
            _ => self.threaded()?.write_shared(chunk),
        }
    }

    fn finish(self) -> io::Result<tempfile::NamedTempFile> {
        match self {
            Self::Direct { mut file, buf } => {
                file.write_all(&buf)?;
                Ok(file)
            }
            Self::Threaded(writer) => writer.finish(),
            Self::Closed => Err(spool_closed()),
        }
    }
}

fn write_through(
    file: &mut tempfile::NamedTempFile,
    buf: &mut Vec<u8>,
    bytes: &[u8],
) -> io::Result<()> {
    file.write_all(buf)?;
    buf.clear();
    file.write_all(bytes)
}

#[derive(Debug)]
pub(crate) struct PayloadSpool {
    dir: PathBuf,
    storage: RefCell<SpoolStorage>,
    holds: Cell<bool>,
    failure: RefCell<Option<io::Error>>,
}

impl PayloadSpool {
    pub(crate) fn beside(output: &Path) -> Option<Self> {
        let dir = parent_dir(output).to_owned();
        let file = Self::create(&dir).ok()?;
        Some(Self {
            dir,
            storage: RefCell::new(SpoolStorage::direct(file)),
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

    fn write_nonempty(&self, empty: bool, write: impl FnOnce(&mut SpoolStorage) -> io::Result<()>) {
        if self.failure.borrow().is_some() || empty {
            return;
        }
        self.holds.set(true);
        self.record(write(&mut self.storage.borrow_mut()));
    }

    fn persist(self, output: &Path) -> Result<()> {
        let written = match self.failure.into_inner() {
            Some(error) => Err(error),
            None => self.storage.into_inner().finish(),
        };
        let mut file = written
            .with_context(|| format!("writing temporary output for {}", output.display()))?;
        file.flush()
            .with_context(|| format!("flushing temporary output for {}", output.display()))?;
        persist_temp(file, output)
    }
}

impl Spool for PayloadSpool {
    fn restart(&self) {
        if self.failure.borrow().is_some() || !self.holds.get() {
            return;
        }
        match Self::create(&self.dir) {
            Ok(file) => {
                *self.storage.borrow_mut() = SpoolStorage::direct(file);
                self.holds.set(false);
            }
            Err(error) => self.record(Err(error)),
        }
    }

    fn append(&self, bytes: &[u8]) {
        self.write_nonempty(bytes.is_empty(), |storage| storage.append(bytes));
    }

    fn append_shared(&self, chunk: std::sync::Arc<Vec<u8>>) {
        self.write_nonempty(chunk.is_empty(), |storage| storage.append_shared(chunk));
    }
}

fn parent_dir(output: &Path) -> &Path {
    output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

pub(crate) fn write_plan_atomic(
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
            companion: false,
        };
        return Ok((report, vec![written]));
    }
    if output_paths(output, plan.outputs()) != [output] {
        let counted = plan.outputs().iter().zip(entities);
        let counted = counted.filter(|(planned, _)| !planned.companion);
        let counted: Vec<usize> = counted.map(|(_, entities)| entities).collect();
        let mut counted = counted.into_iter();
        let mut written = Vec::new();
        let result = plan.write_each(|planned, bytes| {
            let path = output_path(output, planned);
            std::fs::create_dir_all(parent_dir(&path))?;
            write_bytes_atomic(&path, bytes).map_err(io::Error::other)?;
            let entities = if planned.companion {
                None
            } else {
                counted.next()
            };
            written.push(WrittenFile {
                path,
                entities: entities.unwrap_or_default(),
                sha256: Sha256Digest::from_bytes(Sha256::digest(bytes).into()),
                companion: planned.companion,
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
        written.sort_by_key(|file| file.companion);
        return Ok((report, written));
    }
    let (report, sha256) = write_pipelined(output, "temporary output", 1 << 20, true, |writer| {
        Ok(plan.write_to(writer)?)
    })?;
    let sha256 = sha256.ok_or_else(|| anyhow!("spool writer did not compute digest"))?;
    let written = WrittenFile {
        path: output.to_owned(),
        entities: entities.first().copied().unwrap_or_default(),
        sha256,
        companion: false,
    };
    Ok((report, vec![written]))
}

pub(crate) fn persist_decode_sidecar(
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
    write_pipelined(path, "decode sidecar", 2 << 20, false, |writer| {
        DecodeSidecar::write_bound(writer, cadir_sha256, report, fidelity, annotations)?;
        writer.write_all(b"\n")?;
        Ok(())
    })?;
    Ok(())
}

#[derive(Debug)]
pub(crate) enum SidecarPersistOutcome {
    Wrote(PathBuf),
    RemovedStale(PathBuf),
    Absent,
}

struct TempFileWriter<'a> {
    file: &'a mut tempfile::NamedTempFile,
    hasher: Option<Sha256>,
}

impl TempFileWriter<'_> {
    fn finish(self) -> Option<Sha256Digest> {
        self.hasher
            .map(|hasher| Sha256Digest::from_bytes(hasher.finalize().into()))
    }
}

impl Write for TempFileWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        if let Some(hasher) = &mut self.hasher {
            hasher.update(&bytes[..written]);
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
#[allow(clippy::default_trait_access)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::CodecError;
    use std::fs::File;
    #[cfg(feature = "nx")]
    use std::io::Cursor;
    use std::path::Path;

    use super::{check_plan_outputs, FileDestination};
    #[cfg(feature = "nx")]
    use cadmpeg_core::decode::InspectOptions;
    use cadmpeg_ir::SourceFidelity;
    use cadmpeg_ir::{decode_sidecar_path, DecodeSidecar};
    use cadmpeg_registry::DETECTION_PREFIX_LEN;
    #[cfg(feature = "nx")]
    use cadmpeg_registry::{
        resolve_and_inspect_with, InputCatalog, InspectError, Inspected, ResolveSourceError,
        Selection,
    };
    #[cfg(feature = "nx")]
    use cadmpeg_test_support::bytes::{put_u16, put_u32};
    #[cfg(feature = "nx")]
    use cadmpeg_test_support::compound::directory_entry;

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
    fn a_companion_can_be_in_a_folder_that_is_not_there_yet() {
        let dir = tempfile::tempdir().unwrap();
        let (input, paths) = plan_paths(dir.path(), &["meshes/a.stl", "meshes/b.stl"]);
        let check = |overwrite, paths: &[_]| {
            check_plan_outputs(&input, &destination(dir.path(), overwrite), None, paths)
        };
        check(false, &paths).unwrap();
        assert!(!dir.path().join("meshes").exists());
        let mut report = destination(dir.path(), false);
        report.path = dir.path().join("meshes");
        let output = destination(dir.path(), false);
        let error = check_plan_outputs(&input, &output, Some(&report), &paths).unwrap_err();
        assert!(error.to_string().contains("the same path"), "{error}");
        let twice = [paths[1].clone(), paths[1].clone()];
        assert!(check(false, &twice).is_err());
        std::fs::create_dir(dir.path().join("meshes")).unwrap();
        std::fs::write(&paths[2], b"kept").unwrap();
        let error = check(false, &paths).unwrap_err();
        assert!(error.to_string().contains("pass --force"), "{error}");
        check(true, &paths).unwrap();
        std::fs::remove_file(&paths[2]).unwrap();
        std::fs::remove_dir(dir.path().join("meshes")).unwrap();
        std::fs::write(dir.path().join("meshes"), b"a file").unwrap();
        for overwrite in [false, true] {
            let error = check(overwrite, &paths).unwrap_err();
            assert!(error.to_string().contains("is no folder"), "{error}");
        }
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
            1,
            FREE,
            0,
        );
        directory_entry(
            &mut file[directory..directory + SECTOR],
            1,
            "UG_PART",
            1,
            2,
            FREE,
            0,
        );
        directory_entry(
            &mut file[directory..directory + SECTOR],
            2,
            "UG_PART",
            2,
            FREE,
            END,
            0,
        );
        file
    }
}
