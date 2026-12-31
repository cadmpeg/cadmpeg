// SPDX-License-Identifier: Apache-2.0
//! Typed F3D native-namespace helpers for crate tests.

use std::io::Write;

use cadmpeg_ir::codec::write::Encoder;

use crate::F3dCodec;

pub(crate) trait TestEncode {
    fn encode(
        &self,
        ir: &cadmpeg_ir::CadIr,
        output: &mut dyn Write,
    ) -> Result<cadmpeg_ir::report::export::ExportReport, cadmpeg_ir::codec::write::EncodeError>;
}

impl TestEncode for F3dCodec {
    fn encode(
        &self,
        ir: &cadmpeg_ir::CadIr,
        output: &mut dyn Write,
    ) -> Result<cadmpeg_ir::report::export::ExportReport, cadmpeg_ir::codec::write::EncodeError>
    {
        self.plan(cadmpeg_ir::codec::write::EncodeInput::new(ir, None))?
            .write_to(output)
    }
}

pub(crate) fn f3d_native(
    ir: &cadmpeg_ir::document::CadIr,
) -> cadmpeg_f3d_native::native::F3dNative {
    cadmpeg_f3d_native::native::F3dNative::load_inner(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        ir.native
            .namespace_any("f3d")
            .expect("F3D native namespace"),
    )
    .unwrap()
}

#[track_caller]
pub(crate) fn decode_full(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    decode_full_with_options(bytes, &cadmpeg_ir::codec::DecodeOptions::default())
        .expect("admit full F3D decode")
}

#[track_caller]
pub(crate) fn decode_full_valid(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let result = decode_full(bytes);
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    result
}

pub(crate) fn decode_full_with_options(
    bytes: &[u8],
    options: &cadmpeg_ir::codec::DecodeOptions,
) -> Result<cadmpeg_ir::codec::DecodeResult, cadmpeg_ir::codec::DecodeFailure> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes_at(
        bytes,
        &arena,
        &options.policy,
        options.demand,
    )
    .map_err(cadmpeg_ir::codec::DecodeFailure::Codec)?;
    let scan = crate::container::scan_with(
        &ctx,
        root,
        crate::container::ScanOptions::new(crate::container::ScanScope::Write, 1),
    )
    .map_err(cadmpeg_ir::codec::DecodeFailure::Codec)?;
    let decoded = crate::f3z::decode_scanned(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &scan,
    )
    .map_err(cadmpeg_ir::codec::DecodeFailure::Codec)?;
    cadmpeg_ir::codec::DecodeResult::from_decoded(
        &ctx,
        decoded,
        <F3dCodec as cadmpeg_ir::codec::CodecBackend>::FORMAT,
        &options.strictness,
        cadmpeg_ir::codec::ContentDigest::Record,
    )
}

pub(crate) struct F3dNativeMut<'a> {
    ir: &'a mut cadmpeg_ir::document::CadIr,
    native: cadmpeg_f3d_native::native::F3dNative,
}

impl std::ops::Deref for F3dNativeMut<'_> {
    type Target = cadmpeg_f3d_native::native::F3dNative;

    fn deref(&self) -> &Self::Target {
        &self.native
    }
}

impl std::ops::DerefMut for F3dNativeMut<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.native
    }
}

impl Drop for F3dNativeMut<'_> {
    fn drop(&mut self) {
        self.native
            .store(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                self.ir
                    .native
                    .namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
            )
            .unwrap();
    }
}

pub(crate) fn f3d_native_mut(ir: &mut cadmpeg_ir::document::CadIr) -> F3dNativeMut<'_> {
    let native = ir
        .native
        .namespace_any("f3d")
        .map(|namespace| {
            cadmpeg_f3d_native::native::F3dNative::load_inner(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                namespace,
            )
        })
        .transpose()
        .unwrap()
        .unwrap_or_default();
    F3dNativeMut { ir, native }
}

pub(crate) fn add_empty_f3d_native(ir: &mut cadmpeg_ir::document::CadIr) {
    assert!(ir.native.namespace_any("f3d").is_none());
    cadmpeg_f3d_native::native::F3dNative::default()
        .store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        )
        .unwrap();
}

pub(crate) fn update_f3d_native<R>(
    ir: &mut cadmpeg_ir::document::CadIr,
    update: impl FnOnce(&mut cadmpeg_f3d_native::native::F3dNative) -> R,
) -> R {
    let mut native = f3d_native_mut(ir);
    update(&mut native)
}
