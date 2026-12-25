// SPDX-License-Identifier: Apache-2.0
//! Container member listing (ZIP or CFB) and exact member extraction.

use anyhow::{Context, Result};
use cadmpeg_container::compound::{CompoundAllocation, CompoundEntry, CompoundSnapshot};
use cadmpeg_container::{ArchiveSnapshot, EntryRecord};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};

const CFB_MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];

/// ZIP or CFB, decided from the file prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContainerKind {
    /// OLE compound file.
    Cfb,
    /// ZIP archive. Every byte string without the CFB prefix is read as ZIP.
    Zip,
}

impl ContainerKind {
    /// Returns the report label for this container.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Cfb => "cfb",
            Self::Zip => "zip",
        }
    }
}

/// Classifies a container from its prefix.
pub(super) fn detect(bytes: &[u8]) -> ContainerKind {
    if bytes.starts_with(&CFB_MAGIC) {
        ContainerKind::Cfb
    } else {
        ContainerKind::Zip
    }
}

/// An empty stream owns no sectors, so it has no allocation.
fn allocation_label(allocation: Option<CompoundAllocation>) -> Option<&'static str> {
    allocation.map(|allocation| match allocation {
        CompoundAllocation::Regular => "fat",
        CompoundAllocation::Mini => "mini-fat",
    })
}

/// Container members listed from a ZIP archive or a CFB file.
pub(in crate::inspect) enum Listing {
    /// ZIP members.
    Zip {
        entries: Vec<EntryRecord>,
        /// Why the members come from their local headers and not from the
        /// central directory.
        recovered: Option<String>,
    },
    /// CFB directory rows (storages and streams).
    Cfb(Vec<CompoundEntry>),
}

/// Lists ZIP entries or CFB directory members in `bytes`.
///
/// # Errors
///
/// Returns an error when the bytes exceed the resource-limit profile or the
/// ZIP central directory or CFB directory does not parse.
pub(super) fn list(bytes: &[u8], limits: ResourceLimits) -> Result<Listing> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy { limits };
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy)
        .context("the file does not fit the resource-limit profile")?;
    match detect(bytes) {
        ContainerKind::Cfb => {
            let snapshot =
                CompoundSnapshot::new(&ctx, root).context("reading the CFB directory")?;
            Ok(Listing::Cfb(snapshot.entries().to_vec()))
        }
        ContainerKind::Zip => {
            let snapshot =
                ArchiveSnapshot::new(&ctx, root).context("reading the ZIP central directory")?;
            Ok(Listing::Zip {
                entries: snapshot.entries().to_vec(),
                recovered: snapshot.recovery_note(),
            })
        }
    }
}

/// Extracts one ZIP entry or CFB stream.
///
/// The archive `ctx` and arena stay alive in this scope until the view's
/// bytes are copied out; `list` drops them, which is why extraction cannot
/// reuse it.
///
/// # Errors
///
/// Returns an error when the bytes are not a supported container within the
/// limit profile, when no stream or entry has exactly `name`, or when opening
/// the member fails structural, size, or integrity checks.
pub(super) fn extract(bytes: &[u8], limits: ResourceLimits, name: &str) -> Result<Vec<u8>> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy { limits };
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy)
        .context("the file does not fit the resource-limit profile")?;
    match detect(bytes) {
        ContainerKind::Cfb => {
            let snapshot =
                CompoundSnapshot::new(&ctx, root).context("reading the CFB directory")?;
            let entry = snapshot.stream(name).ok_or_else(|| {
                anyhow::anyhow!("{}", missing_compound_member_message(&snapshot, name))
            })?;
            let view = snapshot
                .open(&ctx, entry)
                .with_context(|| format!("opening stream {}", shell_quote(name)))?;
            Ok(view.window().to_vec())
        }
        ContainerKind::Zip => {
            let snapshot =
                ArchiveSnapshot::new(&ctx, root).context("reading the ZIP central directory")?;
            let entry = snapshot
                .entry(name)
                .ok_or_else(|| anyhow::anyhow!("{}", missing_member_message(&snapshot, name)))?;
            let view = snapshot
                .open(&ctx, &entry.name)
                .with_context(|| format!("opening entry {}", shell_quote(name)))?;
            Ok(view.window().to_vec())
        }
    }
}

fn missing_compound_member_message(snapshot: &CompoundSnapshot<'_>, name: &str) -> String {
    let streams = snapshot
        .entries()
        .iter()
        .filter(|entry| matches!(entry, CompoundEntry::Stream(_)))
        .map(CompoundEntry::path);
    format!(
        "no stream is named exactly {}; {}; run `cadmpeg inspect FILE` for the full list",
        shell_quote(name),
        suggestions(streams, name, ["close stream names", "streams include"])
    )
}

/// Builds the error text for a member name with no exact match.
fn missing_member_message(snapshot: &ArchiveSnapshot<'_>, name: &str) -> String {
    let entries = snapshot.entries().iter().map(|entry| entry.name.as_str());
    format!(
        "no entry is named exactly {}; {}; run `cadmpeg inspect container FILE` \
         for the full list",
        shell_quote(name),
        suggestions(entries, name, ["close names", "entries include"])
    )
}

/// The member names to suggest for the absent `name`: those near it and those
/// whose final path component it is, or all. Every name is shell-quoted the way
/// the listing prints it.
fn suggestions<'a>(
    members: impl Iterator<Item = &'a str> + Clone,
    name: &str,
    labels: [&str; 2],
) -> String {
    let is_near = crate::selection::near(name);
    crate::selection::suggestions(
        members,
        |member| is_near(member) || member.rsplit('/').next() == Some(name),
        shell_quote,
        labels,
    )
}

/// Quotes an entry name so it survives a POSIX shell verbatim.
///
/// Fusion `.f3d` entry names hold `[` and `]`, which a shell expands as a glob
/// character class. Single quotes suppress every expansion, and an embedded
/// single quote is closed, escaped, and reopened.
pub(super) fn shell_quote(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    out.push('\'');
    for c in name.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// Formats an entry listing as the JSON command-report envelope.
///
/// Names are raw strings here — shell quoting belongs to the table
/// rendering, not to JSON.
pub(super) fn render_json(listing: &Listing) -> Result<String> {
    let (container_kind, recovered, entries): (_, _, Vec<serde_json::Value>) = match listing {
        Listing::Zip { entries, recovered } => (
            "zip",
            recovered.as_deref(),
            entries
                .iter()
                .map(|entry| {
                    cadmpeg_core::json!({
                        "name": entry.name,
                        "compression": entry.compression.label(),
                        "crc32": entry.crc32,
                        "compressed_size": entry.compressed_size,
                        "uncompressed_size": entry.uncompressed_size,
                        "header_start": entry.header_start,
                        "data_start": entry.data_start,
                        "central_start": entry.central_start,
                    })
                })
                .collect(),
        ),
        Listing::Cfb(rows) => (
            "cfb",
            None,
            rows.iter()
                .map(|entry| match entry {
                    CompoundEntry::Storage(storage) => cadmpeg_core::json!({
                        "kind": "storage",
                        "path": storage.path(),
                        "size": null,
                        "allocation": null,
                        "directory_id": entry.directory_id(),
                    }),
                    CompoundEntry::Stream(stream) => cadmpeg_core::json!({
                        "kind": "stream",
                        "path": stream.path(),
                        "size": stream.logical_size(),
                        "allocation": allocation_label(stream.allocation()),
                        "directory_id": entry.directory_id(),
                    }),
                })
                .collect(),
        ),
    };
    let payload = cadmpeg_core::json!({
        "subcommand": "container",
        "container_kind": container_kind,
        "directory_recovered": recovered,
        "entries": entries,
    });
    let mut rendered = crate::commands::reporting::command_report_json("inspect", &payload)?;
    rendered.push('\n');
    Ok(rendered)
}

/// Formats an entry listing as an aligned table.
pub(super) fn render(listing: &Listing) -> String {
    let mut rows = Vec::new();
    match listing {
        Listing::Zip { entries, .. } => {
            rows.push(format!(
                "{:>10}  {:>10}  {:>12}  {:>12}  {:>8}  {:>10}  name",
                "header", "data", "packed", "unpacked", "method", "crc32"
            ));
            for entry in entries {
                rows.push(format!(
                    "0x{:08x}  {:>10}  {:>12}  {:>12}  {:>8}  0x{:08x}  {}",
                    entry.header_start,
                    entry
                        .data_start
                        .map_or_else(|| "unreadable".into(), |offset| format!("0x{offset:08x}")),
                    entry.compressed_size,
                    entry.uncompressed_size,
                    entry.compression.label(),
                    entry.crc32,
                    shell_quote(&entry.name)
                ));
            }
        }
        Listing::Cfb(entries) => {
            rows.push(format!(
                "{:>4}  {:>8}  {:>12}  {:>8}  path",
                "id", "kind", "size", "alloc"
            ));
            for entry in entries {
                let (kind, size, allocation) = match entry {
                    CompoundEntry::Storage(_) => ("storage", String::new(), ""),
                    CompoundEntry::Stream(stream) => (
                        "stream",
                        stream.logical_size().to_string(),
                        allocation_label(stream.allocation()).unwrap_or(""),
                    ),
                };
                rows.push(format!(
                    "{:>4}  {:>8}  {:>12}  {:>8}  {}",
                    entry.directory_id(),
                    kind,
                    size,
                    allocation,
                    shell_quote(entry.path())
                ));
            }
        }
    }
    let mut out = rows.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::{extract, list, render_json, shell_quote, Listing};
    use cadmpeg_container::compound::CompoundEntry;
    use cadmpeg_core::decode::ResourceLimits;
    use cadmpeg_test_support::compound::compound_fixture;

    #[test]
    fn quotes_plain_names() {
        assert_eq!(shell_quote("Document.xml"), "'Document.xml'");
    }

    #[test]
    fn quotes_bracketed_and_spaced_names() {
        assert_eq!(
            shell_quote("FusionAssetName[Active]/Design.dat"),
            "'FusionAssetName[Active]/Design.dat'"
        );
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("$HOME`x`"), "'$HOME`x`'");
    }

    #[test]
    fn closes_reopens_around_an_embedded_single_quote() {
        // 'it'\''s' concatenates to the four characters it's in a POSIX shell.
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn extracts_a_compound_stream_by_exact_path() {
        let file = compound_fixture();
        assert_eq!(
            extract(&file, ResourceLimits::desktop(), "Payload")
                .expect("synthetic CFB stream extracts"),
            vec![0x5a; 4096]
        );
    }

    #[test]
    fn zip_member_past_the_zstd_window_allowance_names_the_allowance() {
        use cadmpeg_test_support::zip_fixture::{self, RawEntry};

        // A streamed frame as a level-22 encoder writes it: a 128 MiB window
        // and no content size. Laid out by `zip_fixture`: `zip` is built
        // without its `zstd` feature.
        let file = zip_fixture::archive(&[RawEntry::compressed(
            "streamed.bin",
            zip_fixture::ZSTD,
            &zip_fixture::zstd_streamed_frame(27, b"payload"),
            b"payload",
        )]);
        let error = extract(&file, ResourceLimits::desktop(), "streamed.bin")
            .expect_err("the member cannot be expanded");
        let message = format!("{error:#}");
        assert!(
            message.starts_with("opening entry 'streamed.bin': ")
                && message.ends_with("per-expansion allowance"),
            "{message}"
        );
    }

    #[test]
    fn a_listing_from_local_headers_says_so() {
        let file = cadmpeg_test_support::zip_fixture::stored_archive(&[("a.bin", b"payload")]);
        for (bytes, recovered) in [
            (file.as_slice(), false),
            (
                cadmpeg_test_support::zip_fixture::local_members(&file),
                true,
            ),
        ] {
            let listing = list(bytes, ResourceLimits::desktop()).expect("the ZIP lists");
            let json: serde_json::Value =
                serde_json::from_str(&render_json(&listing).expect("JSON")).expect("valid JSON");
            assert_eq!(json["entries"][0]["name"], "a.bin");
            assert_eq!(json["directory_recovered"].is_string(), recovered);
        }
    }

    #[test]
    fn lists_compound_storages_and_streams() {
        let file = compound_fixture();
        let Listing::Cfb(rows) =
            list(&file, ResourceLimits::desktop()).expect("synthetic CFB lists")
        else {
            panic!("expected a CFB listing");
        };
        let payload = rows
            .iter()
            .find(|entry| entry.path() == "Payload")
            .expect("Payload row");
        assert!(matches!(payload, CompoundEntry::Stream(stream) if stream.logical_size() == 4096));
    }
}
