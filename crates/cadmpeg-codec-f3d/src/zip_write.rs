//! Deterministic ZIP write options for Fusion archives.
//!
//! The `zip` crate defaults `version made by` to the host OS (`Unix` on macOS
//! and Linux, `Dos` on Windows). Pin Unix so source-less generation, retained
//! patching, and synthetic fixtures stay byte-identical across CI platforms.
//!
//! The workspace builds `zip` without its `zstd` feature (a libzstd binding),
//! so `zip` can neither expand nor write a Zstandard (method 93) member. A
//! rewrite preserves an unchanged Zstandard frame through the raw ZIP entry.

use std::io::{Read, Seek, Write};

#[cfg(test)]
use cadmpeg_container::compression::expand_zstd_member_owned;
use cadmpeg_core::decode::DecodeContext;
#[cfg(test)]
use cadmpeg_core::decode::{DecodeArena, ExpandSpec};
use cadmpeg_core::CodecError;
#[cfg(test)]
use zip::read::ZipFile;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, System, ZipArchive, ZipWriter};

#[cfg(test)]
use crate::container::read_entry_bounded;

// resource-cap: MAX_INFLATED_ENTRY_BYTES = N
pub(crate) const MAX_INFLATED_ENTRY_BYTES: u64 = 128 * 1024 * 1024;

/// File options with a fixed Unix host OS for cross-platform archive bytes.
pub(crate) fn file_options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .system(System::Unix)
}

/// Whether member `index` is Zstandard, which `zip` cannot expand or write.
///
/// Asked through `by_index_raw`, which builds no decompressor, so it answers
/// for a method `zip` would refuse to open.
#[cfg(test)]
pub(crate) fn is_zstd_member<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
) -> Result<bool, CodecError> {
    let entry = archive
        .by_index_raw(index)
        .map_err(|error| CodecError::malformed(format_args!("invalid ZIP entry: {error}")))?;
    Ok(entry.compression() == CompressionMethod::ZSTD)
}

/// The expanded bytes of member `entry`, named `name`, read in the session
/// `ctx`: a Zstandard member (`zstd`, opened with `by_index_raw`) expanded by
/// [`cadmpeg_container::compression::expand_zstd_member_owned`], any other
/// read through `zip`. Each is held to [`MAX_INFLATED_ENTRY_BYTES`] and to
/// its declared size, and its expansion charges `ctx`. A member that declares
/// more than the per-expansion allowance of `ctx` is `NotImplemented`, so the
/// write declines it and the session stays open. The session reads the
/// archive that holds the member as input, so a member that decodes on read
/// also expands here. Member bytes that do not expand to their declared size
/// and CRC-32 are `Malformed`.
#[cfg(test)]
pub(crate) fn expand_member<R: Read>(
    ctx: &DecodeContext<'_>,
    entry: &mut ZipFile<'_, R>,
    name: &str,
    zstd: bool,
) -> Result<Vec<u8>, CodecError> {
    let declared_size = entry.size();
    check_member_size(ctx, name, declared_size)?;
    let arena = DecodeArena::new();
    let result = ctx.with_arena(&arena, |ctx| {
        ctx.run_part(|| {
            if zstd {
                let crc32 = entry.crc32();
                let compressed_size = entry.compressed_size();
                let stored = read_entry_bounded(entry, compressed_size, name)?;
                expand_zstd_member_owned(ctx, &stored, ExpandSpec::Exact(declared_size), crc32)
            } else {
                let mut expanded = ctx.begin_expand(ExpandSpec::Exact(declared_size))?;
                let mut chunk = [0_u8; 16 * 1024];
                loop {
                    let read = entry.read(&mut chunk)?;
                    if read == 0 {
                        break;
                    }
                    expanded.write(&chunk[..read])?;
                }
                expanded.finalize_owned()
            }
        })
    });
    match result {
        Ok(Err(error @ CodecError::ResourceLimit(_))) => Err(CodecError::NotImplemented(format!(
            "ZIP entry {name}: {error}"
        ))),
        Ok(result) => result,
        Err(error) => Err(error),
    }
    .map_err(|error| match error {
        CodecError::Io(error) => CodecError::malformed(format_args!("ZIP entry {name}: {error}")),
        CodecError::Malformed(message) => {
            CodecError::malformed(format_args!("ZIP entry {name}: {message}"))
        }
        other => other,
    })
}

pub(crate) fn check_member_size(
    ctx: &DecodeContext<'_>,
    name: &str,
    declared_size: u64,
) -> Result<(), CodecError> {
    if declared_size > MAX_INFLATED_ENTRY_BYTES {
        return Err(CodecError::malformed(format_args!(
            "ZIP entry {name} exceeds the {MAX_INFLATED_ENTRY_BYTES}-byte inflated limit"
        )));
    }
    let allowance = ctx.per_expand_allowance();
    if declared_size > allowance {
        return Err(CodecError::NotImplemented(format!(
            "ZIP entry {name} declares {declared_size} expanded bytes, past the \
             {allowance}-byte per-expansion allowance of the session"
        )));
    }
    Ok(())
}

/// Writes Zstandard member `index` back after a rewrite loop has read it.
///
/// Unchanged (`bytes == expanded`), the member is copied as stored, so the
/// output carries the source's frame byte for byte. Changed, it cannot be
/// written as Zstandard and is written as Deflate, with a note naming it.
pub(crate) fn write_zstd_member<R: Read + Seek, W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    archive: &mut ZipArchive<R>,
    index: usize,
    expanded: &[u8],
    bytes: &[u8],
    notes: &mut Vec<String>,
) -> Result<(), CodecError> {
    let entry = archive
        .by_index_raw(index)
        .map_err(|error| CodecError::malformed(format_args!("invalid ZIP entry: {error}")))?;
    if bytes == expanded {
        return zip.raw_copy_file(entry).map_err(|error| {
            CodecError::malformed(format_args!("cannot copy Zstandard ZIP entry: {error}"))
        });
    }
    let name = entry
        .name()
        .map_err(|error| CodecError::malformed(format_args!("invalid ZIP entry name: {error}")))?
        .into_owned();
    drop(entry);
    zip.start_file(name.as_str(), file_options(CompressionMethod::Deflated))
        .map_err(|error| CodecError::malformed(format_args!("cannot write ZIP entry: {error}")))?;
    zip.write_all(bytes)?;
    notes.push(format!(
        "ZIP entry {name} was Zstandard and is written as Deflate: it was edited, and this \
         build has no Zstandard encoder"
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_test_support::zip_fixture::{self, RawEntry};
    use zip::ZipArchive;

    use super::{expand_member, is_zstd_member};

    #[test]
    fn a_zstandard_member_past_its_staging_allowance_leaves_the_session_open() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

        let plain = b"stored Zstandard block";
        let frame = zip_fixture::zstd_stored_frame(plain);
        let allowance = u64::try_from(plain.len()).unwrap();
        assert!(frame.len() > plain.len());
        let archive = zip_fixture::archive(&[RawEntry::compressed(
            "unread.bin",
            zip_fixture::ZSTD,
            &frame,
            plain,
        )]);
        let mut archive = ZipArchive::new(Cursor::new(archive)).unwrap();
        let mut entry = archive.by_index_raw(0).unwrap();
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::default();
        policy.limits.max_decompressed_bytes_per_expand = allowance;
        let session = DecodeContext::new(&arena, &policy, DecodeDepth::Design);

        let error = expand_member(&session, &mut entry, "unread.bin", true).unwrap_err();

        assert!(
            matches!(error, cadmpeg_core::CodecError::NotImplemented(reason)
            if reason.contains("unread.bin"))
        );
        assert_eq!(session.resource_refusal(), None);
    }

    /// A member larger than the 16 MiB a context with no input allows expands, because the
    /// session reads the archive that holds it as input, as on read.
    #[test]
    fn a_zstandard_member_above_the_base_allowance_expands() {
        let plain = (0..17_u32 * 1024 * 1024)
            .map(|index| u8::try_from(index % 251).expect("below 251"))
            .collect::<Vec<_>>();
        let archive = zip_fixture::archive(&[RawEntry::compressed(
            "large.bin",
            zip_fixture::ZSTD,
            &zip_fixture::zstd_stored_frame(&plain),
            &plain,
        )]);
        let session = cadmpeg_core::decode::test_support::desktop_decode_context();
        session
            .charge_input(
                cadmpeg_core::decode::u64_from_index(archive.len()),
                "the archive",
            )
            .expect("the archive fits the session");
        let mut zip = ZipArchive::new(Cursor::new(archive.as_slice())).expect("open the archive");
        assert!(is_zstd_member(&mut zip, 0).expect("read the method"));
        let mut entry = zip.by_index_raw(0).expect("open the member raw");
        let expanded = expand_member(&session, &mut entry, "large.bin", true)
            .expect("expand a member above the base allowance");
        assert!(expanded == plain, "the member expands to its plaintext");
    }
}
