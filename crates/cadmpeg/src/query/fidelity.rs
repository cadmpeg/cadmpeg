// SPDX-License-Identifier: Apache-2.0
//! Fidelity-payload projection and stream extraction for
//! `cadmpeg query fidelity`.
//!
//! The decode sidecar (`<stem>.fidelity.json`) retains source bytes as
//! base64 `retained_records`. The bare view lists them as a table — the
//! extraction address space — and `--stream NAME` reassembles one
//! stream's retained bytes, byte-exactly, into `-o FILE` (or stdout with
//! `--binary-stdout`). The view validates retained record identity, length,
//! and digest before projecting or extracting.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::application::artifact_store::{FileDestination, OptionalFileDestination};
use anyhow::{bail, Context, Result};
use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::source_fidelity::arena_class_name;
use cadmpeg_registry::InputCatalog;
use clap::Args;

use super::{print_json, read_input, sniff_kind, ArtifactKind};

/// Input selection for `query fidelity`.
#[derive(Debug, Args)]
#[command(mut_arg("output", |arg| arg.value_name("FILE").requires("stream")),
    mut_arg("force", |arg| arg.requires("output")))]
pub(crate) struct FidelityArgs {
    /// Decode sidecar (`<stem>.fidelity.json`), or `-` for standard input.
    pub(super) file: PathBuf,
    /// Extract the retained bytes of this source stream instead of
    /// printing the table.
    #[arg(long, value_name = "NAME")]
    stream: Option<String>,
    #[command(flatten)]
    output: OptionalFileDestination,
    /// Stream the extracted bytes to stdout even though they are binary.
    #[arg(long, requires = "stream")]
    binary_stdout: bool,
    /// Write the JSON command report to standard output.
    /// The report holds the record metadata, not the bytes.
    #[arg(long, conflicts_with = "stream")]
    json: bool,
}

impl FidelityArgs {
    /// Resolves the flat clap fields into one fidelity operation.
    pub(super) fn mode(&self) -> Result<FidelityMode<'_>> {
        let Some(stream) = self.stream.as_deref() else {
            return Ok(if self.json {
                FidelityMode::Json
            } else {
                FidelityMode::Table
            });
        };
        let sink = if let Some(file) = self.output.0.as_ref() {
            Sink::File(file)
        } else if self.binary_stdout {
            Sink::Stdout
        } else {
            bail!(
                "retained stream bytes are binary output that a terminal cannot read; \
                 pass `-o FILE` or `--binary-stdout` to stream the bytes anyway"
            );
        };
        Ok(FidelityMode::Extract { stream, sink })
    }
}

#[derive(Debug, Clone, Copy)]
pub(in crate::query) enum FidelityMode<'a> {
    Table,
    Json,
    Extract { stream: &'a str, sink: Sink<'a> },
}

#[derive(Debug, Clone, Copy)]
pub(in crate::query) enum Sink<'a> {
    File(&'a FileDestination),
    Stdout,
}

pub(super) fn run(inputs: &InputCatalog, file: &Path, mode: FidelityMode<'_>) -> Result<()> {
    super::load::refuse_native(
        inputs,
        file,
        "fidelity",
        "a .fidelity.json decode sidecar",
        "cadmpeg dump FILE -o doc.cadir.json && cadmpeg query fidelity doc.cadir.fidelity.json",
    )?;
    let bytes = read_input(file, None)?;
    match sniff_kind(&bytes, file)? {
        ArtifactKind::Sidecar => {}
        ArtifactKind::Cadir => bail!(
            "{} is a CADIR document; the fidelity payload lives in the \
             `<stem>.fidelity.json` decode sidecar `cadmpeg dump` writes \
             next to it",
            file.display()
        ),
        ArtifactKind::Report => bail!(
            "{} is a command report; the fidelity payload lives in the \
             `<stem>.fidelity.json` decode sidecar `cadmpeg dump` writes",
            file.display()
        ),
    }
    let text = std::str::from_utf8(&bytes)
        .with_context(|| format!("reading the decode sidecar {} as UTF-8", file.display()))?;
    let (sidecar, notes) = cadmpeg_ir::DecodeSidecar::read(text)
        .with_context(|| format!("validating the decode sidecar {}", file.display()))?;
    for note in notes {
        eprintln!(
            "{}: {}",
            cadmpeg_ir::report::strictness::code_name(&note.code),
            note.message
        );
    }
    let Some(payload) = &sidecar.fidelity else {
        if matches!(mode, FidelityMode::Extract { .. }) {
            bail!("the sidecar fidelity is unread; no stream can be extracted");
        }
        if matches!(mode, FidelityMode::Json) {
            print_json("fidelity", cadmpeg_core::json!({"status": "unread"}))?;
        } else {
            println!("sidecar fidelity is unread");
        }
        return Ok(());
    };

    match mode {
        FidelityMode::Extract { stream, sink } => extract(file, payload, stream, sink),
        FidelityMode::Json => {
            let records: Vec<serde_json::Value> = payload
                .retained_records()
                .iter()
                .map(|(id, record)| {
                    cadmpeg_core::json!({
                        "id": id,
                        "stream": record.stream(),
                        "offset": record.offset(),
                        "byte_len": record.byte_len(),
                        "data_retained": record.data().is_some(),
                        "untyped": class_names(record.untyped()),
                    })
                })
                .collect();
            let value = cadmpeg_core::json!({
                "decode_digest": payload.decode_digest,
                "file_digests": payload.file_digests,
                "content_digest": payload.content_digest,
                "codec_digests": payload.codec_digests,
                "unrepresented": class_names(&payload.unrepresented()),
                "annotations": {
                    "streams": payload.annotations.stream_count(),
                    "provenance": payload.annotations.provenance.len(),
                    "exactness": payload.annotations.exactness().len(),
                },
                "retained_records": records,
            });
            print_json("fidelity", value)?;
            Ok(())
        }
        FidelityMode::Table => {
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            super::write_tsv_row(
                &mut out,
                ["stream", "offset", "bytes", "data", "untyped", "id"],
            )?;
            for (id, record) in payload.retained_records() {
                let offset = record.offset().to_string();
                let byte_len = record.byte_len().to_string();
                let untyped = class_list(record.untyped());
                super::write_tsv_row(
                    &mut out,
                    [
                        record.stream(),
                        offset.as_str(),
                        byte_len.as_str(),
                        if record.data().is_some() { "yes" } else { "no" },
                        untyped.as_str(),
                        id.as_str(),
                    ],
                )?;
            }
            std::io::Write::flush(&mut out)?;
            if payload.retained_records().is_empty() {
                eprintln!("(this sidecar retains no source records)");
            }
            eprintln!(
                "decoded file sha256 {}; {} component file digest(s); unrepresented: {}",
                payload.decode_digest,
                payload.file_digests.len(),
                class_list(&payload.unrepresented()),
            );
            eprintln!(
                "annotations: {} streams, {} provenance entries, {} exactness \
                 notes; extract retained bytes with `cadmpeg query fidelity \
                 FILE --stream NAME -o OUT`",
                payload.annotations.stream_count(),
                payload.annotations.provenance.len(),
                payload.annotations.exactness().len(),
            );
            Ok(())
        }
    }
}

fn class_names(classes: &BTreeSet<cadmpeg_core::decode::ArenaClass>) -> Vec<&'static str> {
    classes.iter().copied().map(arena_class_name).collect()
}

fn class_list(classes: &BTreeSet<cadmpeg_core::decode::ArenaClass>) -> String {
    if classes.is_empty() {
        return "-".to_owned();
    }
    class_names(classes).join(",")
}

fn extract(
    input: &Path,
    payload: &cadmpeg_ir::SourceFidelity,
    stream: &str,
    sink: Sink<'_>,
) -> Result<()> {
    const SHOWN: usize = 20;
    let selected: Vec<(
        &cadmpeg_ir::ids::UnknownId,
        &cadmpeg_ir::RetainedSourceRecord,
    )> = payload
        .retained_records()
        .iter()
        .filter(|(_, record)| record.stream() == stream)
        .collect();
    if selected.is_empty() {
        if payload.retained_records().is_empty() {
            bail!("this sidecar retains no source records");
        }
        let mut streams: Vec<&str> = payload
            .retained_records()
            .values()
            .map(cadmpeg_ir::RetainedSourceRecord::stream)
            .collect();
        streams.sort_unstable();
        streams.dedup();
        bail!(
            "no retained record has stream {stream:?}; retained streams: {}",
            NamedCount::showing(SHOWN).with(&streams)
        );
    }
    let mut matched = Vec::new();
    let mut missing = Vec::new();
    for (id, record) in selected {
        match record.data() {
            Some(data) => matched.push((id, record, data)),
            None => missing.push(id.as_str()),
        }
    }
    if !missing.is_empty() {
        bail!(
            "stream {stream:?} is retained without bytes (extent and digest \
             only) for: {}",
            missing.join(", ")
        );
    }
    matched.sort_by_key(|(_, record, _)| record.offset());
    let mut expected_offset: Option<u64> = None;
    for (_, record, _) in &matched {
        if let Some(expected) = expected_offset {
            if record.offset() != expected {
                let extents: Vec<String> = matched
                    .iter()
                    .map(|(id, record, _)| {
                        format!("{}+{} ({id})", record.offset(), record.byte_len())
                    })
                    .collect();
                bail!(
                    "the retained extents of stream {stream:?} are not \
                     contiguous: {}; extract records individually (their \
                     `data` fields are base64)",
                    extents.join(", ")
                );
            }
        }
        expected_offset = Some(record.end_offset());
    }

    let write_stream = |writer: &mut dyn Write| -> Result<()> {
        for (_, _, data) in &matched {
            writer.write_all(data)?;
        }
        Ok(())
    };
    match sink {
        Sink::File(destination) => {
            destination.write_with(input, write_stream)?;
            eprintln!(
                "wrote {} bytes from {} record(s) of stream {stream:?} to {}",
                matched.iter().map(|(_, _, data)| data.len()).sum::<usize>(),
                matched.len(),
                destination.path.display()
            );
            Ok(())
        }
        Sink::Stdout => {
            write_stream(&mut std::io::stdout().lock()).context("writing extracted bytes to stdout")
        }
    }
}
