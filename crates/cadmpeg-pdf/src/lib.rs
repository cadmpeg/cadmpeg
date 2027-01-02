// SPDX-License-Identifier: Apache-2.0
//! Shared bounded ISO 32000 PDF container reader for 3D CAD codecs.
//!
//! Supports cross-reference tables, cross-reference streams, hybrid `/XRefStm`
//! files, incremental `/Prev` update chains, `/Type /ObjStm` object streams,
//! indirect `/Length` resolution, scan-based recovery for damaged tables,
//! standard stream filters (`FlateDecode`, `LZWDecode`, `ASCIIHexDecode`,
//! `ASCII85Decode`, `RunLengthDecode`, `Crypt`) with TIFF/PNG predictors,
//! empty-password decryption (RC4 40–128 bit, AES-128, AES-256 R5/R6,
//! `Identity`, unencrypted metadata), 3D/RichMedia/embedded-file extraction,
//! typed 3D views, and non-3D attachment listing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod crypto;
mod decrypt;
mod document;
mod filters;
mod lex;
mod lzw;
mod model3d;
mod object;
mod predictor;
mod summary;
mod views;
mod xref;

pub use document::{parse_pdf_header, DecodedStream, PdfError, PdfHeader, PdfPageInfo};
pub use filters::FilterSpec;
pub use model3d::{
    detect_pdf, extract_3d_document, Extracted3dStream, OtherPdfStream, Pdf3dActivation,
    Pdf3dAnnotation, PdfAttachment, PdfCalloutAnnotation, PdfDiagnostic, PdfDiagnosticKind,
    PdfExtraction, StreamEmbedding, StreamLinkStatus, Target3dFormat, MAX_PDF_SCAN_WORK,
};
pub use object::{PdfDict, PdfObj, PdfObjId, PdfStreamRef};
pub use views::{
    Pdf3dComment, Pdf3dCrossSection, Pdf3dMeasure, Pdf3dNodeOverride, Pdf3dProjection, Pdf3dView,
    PdfAnimationStyle, PdfBackground, PdfClipStyle, PdfFaceColor, PdfLightingScheme,
    PdfProjectionDetails, PdfRenderMode, PdfRenderModeKind, PdfScaleBinding,
};

#[cfg(test)]
mod integration_tests;
