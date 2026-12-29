// SPDX-License-Identifier: Apache-2.0
//! Autodesk ASM binary (SMBH) seed builders.

use std::io::{self, Cursor, Write};

use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

pub const SEED_LINEAR_TOLERANCE: f64 = 1.0e-6;
pub const SEED_ANGULAR_TOLERANCE: f64 = 1.0e-10;

pub use cadmpeg_asm::test_support::tokens::{
    t_dbl as push_tagged_f64, t_end, t_long, t_pos, t_ref, t_vec,
    try_push_u8_string as push_u8_string, try_t_ident as t_ident, try_t_subident as t_subident,
};

pub fn smbh_header_prefix() -> io::Result<Vec<u8>> {
    let mut b = Vec::new();
    b.extend_from_slice(b"ASM BinaryFile8<");
    b.extend_from_slice(&[0u8; 8]);
    b.extend_from_slice(&7u64.to_be_bytes());
    b.extend_from_slice(&3u64.to_be_bytes());
    b.extend_from_slice(&[0u8; 7]);
    push_u8_string(&mut b, "Autodesk Neutron")?;
    push_u8_string(&mut b, "ASM 231.6.3.65535 OSX")?;
    push_u8_string(&mut b, "Tue Mar 31 16:16:19 2026")?;
    push_tagged_f64(&mut b, 60.0);
    push_tagged_f64(&mut b, SEED_LINEAR_TOLERANCE);
    push_tagged_f64(&mut b, SEED_ANGULAR_TOLERANCE);
    Ok(b)
}

pub fn synthetic_mixed_smbh() -> io::Result<Vec<u8>> {
    let mut out = smbh_header_prefix()?;
    out.extend_from_slice(&cadmpeg_asm::test_support::tokens::synthetic_mixed_smbh_records());
    Ok(out)
}

pub fn synthetic_smbh() -> io::Result<Vec<u8>> {
    let mut b = smbh_header_prefix()?;
    t_ident(&mut b, "body")?;
    t_end(&mut b);
    t_end(&mut b);
    t_ident(&mut b, "delta_state")?;
    b.extend_from_slice(&[0u8; 16]);
    Ok(b)
}

pub fn empty_zip() -> Result<Vec<u8>, ZipError> {
    let zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    Ok(zip.finish()?.into_inner())
}

pub fn bare_zip_with_txt() -> Result<Vec<u8>, ZipError> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("readme.txt", stored)?;
    zip.write_all(b"hello")?;
    Ok(zip.finish()?.into_inner())
}

pub fn corrupt_zip_magic() -> Result<Vec<u8>, ZipError> {
    let mut data = empty_zip()?;
    data[0] = 0xFF;
    data[1] = 0xFF;
    Ok(data)
}

pub fn truncated_smbh() -> Result<Vec<u8>, ZipError> {
    let mut smbh = synthetic_smbh()?;
    smbh.truncate(60);
    f3d_with_smbh(&smbh)
}

pub fn f3d_with_smbh(smbh: &[u8]) -> Result<Vec<u8>, ZipError> {
    cadmpeg_codec_f3d::fuzz::archive_with_smbh(smbh)
        .map_err(|error| ZipError::Io(io::Error::other(error.to_string())))
}

pub fn synthetic_f3d(include_smbh: bool) -> Result<Vec<u8>, ZipError> {
    let folder = "FusionAssetName[Active]";
    let smbh = synthetic_smbh()?;
    let mut smb = synthetic_smbh()?;
    smb.truncate(60);
    let thumbnail = b"\x89PNG";
    let smb_name = format!("{folder}/Breps.BlobParts/Body1.smb");
    let bulk_name = format!("{folder}/FusionDesignSegmentType1/BulkStream.dat");
    let preview_name = format!("{folder}/Previews/thumbnail.png");
    let smbh_name = format!("{folder}/Breps.BlobParts/Body1.smbh");
    let mut members = vec![
        (smb_name.as_str(), smb.as_slice()),
        (bulk_name.as_str(), b"design-bulk".as_slice()),
        (preview_name.as_str(), thumbnail.as_slice()),
    ];
    if include_smbh {
        members.insert(0, (smbh_name.as_str(), smbh.as_slice()));
    }
    cadmpeg_codec_f3d::fuzz::archive_with_members(&members)
        .map_err(|error| ZipError::Io(io::Error::other(error.to_string())))
}

#[cfg(test)]
mod identifier_tests {
    use super::t_ident;

    #[test]
    fn identifier_length_is_checked_before_writing() {
        let mut bytes = Vec::new();
        t_ident(&mut bytes, "é").expect("two-byte identifier");
        assert_eq!(bytes, [0x0d, 2, 0xc3, 0xa9]);
        assert!(t_ident(&mut bytes, &"x".repeat(256)).is_err());
        assert_eq!(bytes, [0x0d, 2, 0xc3, 0xa9]);
    }
}
