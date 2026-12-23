// SPDX-License-Identifier: Apache-2.0
//! The decode of a generated document, its writes, and the curve edits and
//! checks that the round trips share.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::SourceFidelity;
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::zip_fixture::f3d_with_smbh;
use crate::F3dCodec;

/// Decode `bytes` under the default options.
#[track_caller]
pub(crate) fn decode(bytes: Vec<u8>, context: &str) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect(context)
}

/// Decode the generated document that holds `smbh`.
#[track_caller]
pub(crate) fn decode_smbh(smbh: &[u8], context: &str) -> DecodeResult {
    decode(f3d_with_smbh(smbh), context)
}

/// The decoded model without its source image and its unknown records, so that
/// a write generates each record.
#[track_caller]
pub(crate) fn into_source_less(decoded: impl Into<EditableDecodeResult>) -> CadIr {
    let (mut ir, _, _) = decoded.into().into_parts();
    ir.source = None;
    ir.set_native_unknowns(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        "f3d",
        &[],
    )
    .unwrap();
    ir
}

/// Write `ir` with no source document.
#[track_caller]
pub(crate) fn write(ir: &CadIr, context: &str) -> Vec<u8> {
    write_reported(ir, context).1
}

/// [`write`], with the report of the write.
#[track_caller]
pub(crate) fn write_reported(ir: &CadIr, context: &str) -> (ExportReport, Vec<u8>) {
    let mut encoded = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(ir, None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .expect(context);
    (report, encoded)
}

/// Write `ir` with no source document and decode the written document.
#[track_caller]
pub(crate) fn write_and_decode(
    ir: &CadIr,
    write_context: &str,
    decode_context: &str,
) -> DecodeResult {
    decode(write(ir, write_context), decode_context)
}

/// Write `ir` over its retained source and decode the written document.
#[track_caller]
pub(crate) fn rewrite_and_decode(
    ir: &CadIr,
    source_fidelity: &SourceFidelity,
    write_context: &str,
    decode_context: &str,
) -> DecodeResult {
    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(ir, source_fidelity, &mut regenerated)
        .expect(write_context);
    decode(regenerated, decode_context)
}

/// Write `ir` over its retained source and decode the written document with its
/// source-backed native arenas.
#[track_caller]
pub(crate) fn rewrite_and_decode_full(
    ir: &CadIr,
    source_fidelity: &SourceFidelity,
    write_context: &str,
) -> DecodeResult {
    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(ir, source_fidelity, &mut regenerated)
        .expect(write_context);
    crate::test_support::native_fixture::decode_full(&regenerated)
}

/// Decode the generated document that holds `smbh`, with its source-backed
/// native arenas.
#[track_caller]
pub(crate) fn decode_full_smbh(smbh: &[u8]) -> DecodeResult {
    crate::test_support::native_fixture::decode_full(&f3d_with_smbh(smbh))
}

/// Replace the geometry of the curve `id` with the line through `[x, y, z]`
/// along `[dx, dy, dz]`.
#[track_caller]
pub(crate) fn set_line(
    ir: &mut CadIr,
    id: &CurveId,
    [x, y, z]: [f64; 3],
    [dx, dy, dz]: [f64; 3],
    missing: &str,
) {
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == *id)
        .expect(missing)
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            cadmpeg_ir::math::Point3::new(x, y, z),
            cadmpeg_ir::math::Vector3::new(dx, dy, dz).unit().unwrap(),
        )
        .unwrap(),
    ));
}

/// Assert that the curve `id` is the degree-one NURBS curve over
/// `[start, end]`.
#[track_caller]
pub(crate) fn assert_linear_curve(ir: &CadIr, id: &CurveId, [start, end]: [f64; 2]) {
    assert!(
        matches!(
            ir.geometry
                .curves
                .iter()
                .find(|curve| curve.id == *id)
                .map(|curve| &curve.geometry),
            Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)))
                if curve.degree() == 1 && curve.knots().as_slice() == [start, start, end, end]
        ),
        "{id:?}"
    );
}
