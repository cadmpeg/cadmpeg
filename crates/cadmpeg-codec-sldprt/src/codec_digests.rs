// SPDX-License-Identifier: Apache-2.0
//! The codec digests (§3.1, Rule B) the SLDPRT decoder records for its patch
//! path, and the writer's lookup of them. `docs/formats/sldprt.md` §12 lists
//! the keys.
//!
//! The decode stages record each digest among the source attributes of the
//! document they build; the decode moves them into the sidecar before it
//! returns, so the document holds none.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::source_fidelity::CodecDigests;
use cadmpeg_ir::CadIr;

pub(crate) const KEYS: [&str; 6] = [
    "brep_local_sha256",
    crate::codec_digests::LINEAR_TOLERANCE_LOCAL_DIGEST_ATTRIBUTE,
    crate::codec_digests::PMI_LOCAL_DIGEST_ATTRIBUTE,
    crate::codec_digests::SWOBJECTS_LOCAL_DIGEST_ATTRIBUTE,
    crate::codec_digests::SWOBJECTS_MATERIAL_LOCAL_DIGEST_ATTRIBUTE,
    crate::codec_digests::SWOBJECTS_METADATA_IDENTITY_LOCAL_DIGEST_ATTRIBUTE,
];

pub(crate) fn move_to_sidecar(decoded: &mut Decoded) -> Result<(), CodecError> {
    let digests = take(&mut decoded.ir)?;
    decoded.source_fidelity.codec_digests.extend(digests);
    Ok(())
}

fn take(ir: &mut CadIr) -> Result<CodecDigests, CodecError> {
    let mut digests = CodecDigests::new();
    let Some(source) = ir.source.as_mut() else {
        return Ok(digests);
    };
    for key in KEYS {
        if let Some((key, value)) = source.attributes.remove_entry(key) {
            let digest = sha256(&key, value)?;
            digests.insert(key, digest);
        }
    }
    Ok(digests)
}

fn sha256(key: &NonBlankString, value: String) -> Result<Sha256Digest, CodecError> {
    Sha256Digest::try_from(value).map_err(|_| {
        CodecError::malformed(format_args!(
            "SLDPRT codec digest {key} is no SHA-256 digest"
        ))
    })
}

pub(crate) fn baseline<'a>(digests: &'a CodecDigests, key: &str) -> Option<&'a str> {
    digests.get(key).map(Sha256Digest::as_str)
}

pub(crate) const SWOBJECTS_LOCAL_DIGEST_ATTRIBUTE: &str = "sldprt_swobjects_local_sha256";

pub(crate) const SWOBJECTS_MATERIAL_LOCAL_DIGEST_ATTRIBUTE: &str =
    "sldprt_swobjects_material_local_sha256";

pub(crate) const SWOBJECTS_METADATA_IDENTITY_LOCAL_DIGEST_ATTRIBUTE: &str =
    "sldprt_swobjects_metadata_identity_local_sha256";

pub(crate) const PMI_LOCAL_DIGEST_ATTRIBUTE: &str = "sldprt_pmi_local_sha256";

pub(crate) const LINEAR_TOLERANCE_LOCAL_DIGEST_ATTRIBUTE: &str =
    "sldprt_linear_tolerance_local_sha256";
