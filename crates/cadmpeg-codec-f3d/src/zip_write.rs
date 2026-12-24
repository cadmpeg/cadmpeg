//! Rewriting of Fusion ZIP archives.
//!
//! The workspace builds `zip` without its `zstd` feature (a libzstd binding),
//! so `zip` can neither expand nor write a Zstandard (method 93) member. A
//! rewrite preserves an unchanged Zstandard frame through the raw ZIP entry.

use std::io::{Cursor, Write as _};
#[cfg(test)]
use std::io::{Read, Seek};

#[cfg(test)]
use cadmpeg_container::compression::expand_zstd_member_owned;
use cadmpeg_container::member_options;
use cadmpeg_core::decode::DecodeContext;
#[cfg(test)]
use cadmpeg_core::decode::{DecodeArena, ExpandSpec};
use cadmpeg_core::CodecError;
use zip::read::ZipFile;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[cfg(test)]
use crate::container::read_entry_bounded;

// resource-cap: MAX_INFLATED_ENTRY_BYTES = N
pub(crate) const MAX_INFLATED_ENTRY_BYTES: u64 = 128 * 1024 * 1024;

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
    check_member_size(ctx, name, entry)?;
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

/// Holds the declared size of member `entry`, named `name`, to
/// [`MAX_INFLATED_ENTRY_BYTES`], and to the per-expansion allowance of `ctx`
/// when the member is compressed.
fn check_member_size<R>(
    ctx: &DecodeContext<'_>,
    name: &str,
    entry: &ZipFile<'_, R>,
) -> Result<(), CodecError>
where
    R: std::io::Read,
{
    let declared_size = entry.size();
    if declared_size > MAX_INFLATED_ENTRY_BYTES {
        return Err(CodecError::malformed(format_args!(
            "ZIP entry {name} exceeds the {MAX_INFLATED_ENTRY_BYTES}-byte inflated limit"
        )));
    }
    let allowance = ctx.per_expand_allowance();
    if entry.compression() != CompressionMethod::Stored && declared_size > allowance {
        return Err(CodecError::NotImplemented(format!(
            "ZIP entry {name} declares {declared_size} expanded bytes, past the \
             {allowance}-byte per-expansion allowance of the session"
        )));
    }
    Ok(())
}

/// Copies the ZIP `source` member by member, in its order and with its
/// methods, with the bytes that `change` makes of each member. `open` gives
/// the expanded bytes of a member, and `archive` names the archive in an error.
///
/// A Zstandard member that `change` leaves alone is copied as stored, so the
/// output carries the frame of the source byte for byte. An edited one cannot
/// be written as Zstandard: it is written as Deflate, with a note that names it.
pub(crate) fn rewrite<'source, Expanded: AsRef<[u8]>>(
    ctx: &DecodeContext<'_>,
    source: &'source [u8],
    archive: &str,
    notes: &mut Vec<String>,
    mut open: impl FnMut(&str, &ZipFile<'_, Cursor<&'source [u8]>>) -> Result<Expanded, CodecError>,
    mut change: impl FnMut(&str, &mut Vec<u8>, &mut Vec<String>) -> Result<(), CodecError>,
) -> Result<Vec<u8>, CodecError> {
    let failed = |step: &str, error: zip::result::ZipError| {
        CodecError::malformed(format_args!("cannot {step} {archive} ZIP: {error}"))
    };
    let mut members =
        ZipArchive::new(Cursor::new(source)).map_err(|error| failed("open", error))?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..members.len() {
        let entry = members
            .by_index_raw(index)
            .map_err(|error| failed("read an entry of", error))?;
        let name = entry
            .name()
            .map_err(|error| {
                CodecError::malformed(format_args!("invalid ZIP entry name: {error}"))
            })?
            .into_owned();
        check_member_size(ctx, &name, &entry)?;
        let expanded = open(&name, &entry)?;
        let expanded = expanded.as_ref();
        let method = entry.compression();
        let zstd = method == CompressionMethod::ZSTD;
        if entry.is_dir() {
            if !expanded.is_empty() {
                return Err(CodecError::NotImplemented(format!(
                    "ZIP directory {name} carries a payload"
                )));
            }
            let written = if zstd {
                zip.raw_copy_file(entry)
            } else {
                zip.add_directory(name, member_options(method))
            };
            written.map_err(|error| failed("write a directory of", error))?;
            continue;
        }
        let mut bytes = expanded.to_vec();
        change(&name, &mut bytes, notes)?;
        if zstd && bytes == expanded {
            zip.raw_copy_file(entry)
                .map_err(|error| failed("copy an entry of", error))?;
            continue;
        }
        let method = if zstd {
            notes.push(format!(
                "ZIP entry {name} was Zstandard and is written as Deflate: it was edited, and \
                 this build has no Zstandard encoder"
            ));
            CompressionMethod::Deflated
        } else {
            method
        };
        zip.start_file(name, member_options(method))
            .map_err(|error| failed("write an entry of", error))?;
        zip.write_all(&bytes)?;
    }
    Ok(zip
        .finish()
        .map_err(|error| failed("finish", error))?
        .into_inner())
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
