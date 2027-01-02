// SPDX-License-Identifier: Apache-2.0
//! Alibre dialect identity: which registry row a part is, and how it was
//! admitted.
//!
//! The host row follows the leading bytes of the `SAB_DATA` stream. The magic
//! `ACIS BinaryFile` with a framed header selects `alibre:cfb-acis-binary`,
//! admitted. Any other `SAB_DATA` content is `alibre:unknown`, refused: decode
//! returns [`cadmpeg_core::CodecError::UnsupportedDialect`]. A compound file with
//! the `CONSTITUENTS` and `STEP_DATA` streams and no `SAB_DATA` stream is an
//! assembly, `alibre:cfb-assembly`, admitted, with no kernel layer, unless it
//! carries Alibre drawing workspace evidence. A compound file without
//! `SAB_DATA` that carries Alibre drawing workspace evidence (a dedicated
//! Alibre drawing stream, a `VERSION` stream with kind `3`, `PROP_DATA` with
//! `subType = 3`, or `STEP_DATA` drawing workspace entities) is a drawing,
//! `alibre:ad-drw`, admitted, with no kernel layer.
//! The ACIS save format is banded on the separate `acis:` kernel layer owned by
//! `cadmpeg-asm`. Save format 33, which every committed Alibre part declares, is
//! admitted, as are the verified Spatial ACIS bands (217 and 218); any other
//! save format is unverified and charged.

use cadmpeg_asm::acis_header;
use cadmpeg_asm::kernel_header::BinaryHeader;
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::AlibreLossCode;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{
    ALIBRE_AD_DRW, ALIBRE_CFB_ACIS_BINARY, ALIBRE_CFB_ASSEMBLY, ALIBRE_UNKNOWN,
};

pub(crate) struct KernelStream {
    pub(crate) header: BinaryHeader,
    pub(crate) records_at: usize,
}

/// Parses the ACIS binary header of a `SAB_DATA` stream.
///
/// `None` when the stream has no ACIS binary magic or no record-stream
/// boundary.
pub(crate) fn kernel_stream(bytes: &[u8]) -> Option<KernelStream> {
    let header = acis_header::parse(bytes)?;
    let records_at = header.record_stream_start(bytes)?;
    Some(KernelStream { header, records_at })
}

pub(crate) struct Classification {
    pub(crate) host: DialectMatch,
    pub(crate) kernel: Option<DialectMatch>,
}

/// Classifies a `SAB_DATA` stream by its header, and by its ACIS magic where
/// the header gives no record stream.
pub(crate) fn classify(bytes: &[u8], kernel: Option<&KernelStream>) -> Classification {
    let host = if kernel.is_some() || acis_header::has_acis_magic(bytes) {
        DialectMatch::admitted(ALIBRE_CFB_ACIS_BINARY)
    } else {
        DialectMatch::refused(ALIBRE_UNKNOWN)
    };
    Classification {
        host,
        kernel: kernel.map(|stream| cadmpeg_asm::dialect::classify_alibre(&stream.header)),
    }
}

pub(crate) fn classify_assembly() -> Classification {
    Classification {
        host: DialectMatch::admitted(ALIBRE_CFB_ASSEMBLY),
        kernel: None,
    }
}

pub(crate) fn classify_part_unopened() -> Classification {
    Classification {
        host: DialectMatch::admitted(ALIBRE_CFB_ACIS_BINARY),
        kernel: None,
    }
}

pub(crate) fn classify_drawing() -> Classification {
    Classification {
        host: DialectMatch::admitted(ALIBRE_AD_DRW),
        kernel: None,
    }
}

impl Classification {
    pub(crate) fn kernel_loss(&self) -> Option<LossNote> {
        let kernel = self.kernel.as_ref()?;
        cadmpeg_asm::dialect::unverified_message("the SAB_DATA stream", kernel)
            .map(|message| AlibreLossCode::SourceDialectUnverified.note(message))
    }

    pub(crate) fn layers(self) -> Result<DialectLayers, CodecError> {
        let layers = DialectLayers::of(self.host);
        match self.kernel {
            Some(kernel) => layers.with(kernel),
            None => Ok(layers),
        }
        .map_err(CodecError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::{classify, kernel_stream};
    use crate::loss::AlibreLossCode;
    use cadmpeg_core::dialect::Admission;

    fn acis_stream(save_format: u32) -> Vec<u8> {
        let mut bytes = b"ACIS BinaryFile".to_vec();
        for value in [save_format, 0, 1, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["Alibre, Inc", "ACIS 33.0.1 NT", "date"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).unwrap());
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [10.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn save_formats_outside_the_verified_bands_are_unverified_and_charged() {
        for save_format in [0, 3200, 3400] {
            let bytes = acis_stream(save_format);
            let stream = kernel_stream(&bytes).unwrap();
            let classification = classify(&bytes, Some(&stream));
            let kernel = classification.kernel.as_ref().unwrap();
            assert!(
                matches!(kernel.admission(), Admission::Unverified { .. }),
                "{save_format}"
            );
            let loss = classification.kernel_loss().expect("a charged loss");
            assert_eq!(loss.code, AlibreLossCode::SourceDialectUnverified.kind());
        }
    }

    #[test]
    fn the_shared_verified_bands_stay_admitted() {
        for save_format in [21_700, 21_800] {
            let bytes = acis_stream(save_format);
            let stream = kernel_stream(&bytes).unwrap();
            let classification = classify(&bytes, Some(&stream));
            let kernel = classification.kernel.as_ref().unwrap();
            assert_eq!(kernel.admission(), &Admission::Admitted, "{save_format}");
            assert!(classification.kernel_loss().is_none(), "{save_format}");
        }
    }
}
