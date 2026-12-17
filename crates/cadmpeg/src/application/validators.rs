// SPDX-License-Identifier: Apache-2.0
//! Application resource session for composed document validation.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::check::ValidationReport;
use cadmpeg_measure::WorkProfile;
use cadmpeg_registry::{GeometryFindings, InputCatalog};

use super::document::LoadedDocument;
use super::refusal::{ApplicationError, RefusalStage};

/// Validate a loaded document under one session and retain check-stage
/// refusals. `work` sets the allowance of the measurement findings pass, and
/// `geometry` the measurement findings it adds.
pub(crate) fn validate_loaded(
    inputs: &InputCatalog,
    document: &LoadedDocument,
    policy: &DecodePolicy,
    work: WorkProfile,
    geometry: GeometryFindings,
) -> Result<ValidationReport, ApplicationError> {
    validate_loaded_with_demand(
        inputs,
        document,
        policy,
        work,
        geometry,
        DecodeDemand::everything(),
    )
}

/// Validate a conversion with the same native selection as its decode.
pub(crate) fn validate_loaded_with_demand(
    inputs: &InputCatalog,
    document: &LoadedDocument,
    policy: &DecodePolicy,
    work: WorkProfile,
    geometry: GeometryFindings,
    demand: DecodeDemand,
) -> Result<ValidationReport, ApplicationError> {
    let arena = DecodeArena::new();
    let result = (|| {
        let ctx = DecodeContext::for_loaded_input_with_demand(
            &arena,
            policy,
            document.input_bytes,
            demand,
        )?;
        let report = cadmpeg_registry::check_with_context(
            &ctx,
            inputs,
            &document.ir,
            document.fidelity(),
            work,
            geometry,
        )?;
        ctx.finish_session()?;
        Ok::<_, CodecError>(report)
    })();
    result.map_err(|error| ApplicationError::from(error).at_stage(RefusalStage::Check))
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "nx")]
    mod deltas_source;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::CadIr;
    use cadmpeg_registry::validate_native;
    use cadmpeg_registry::InputCatalog;

    fn findings(inputs: &InputCatalog, ir: &CadIr) -> Vec<cadmpeg_ir::report::check::Finding> {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("validation context");
        validate_native(&ctx, inputs, ir, None).expect("validation fits service policy")
    }

    #[test]
    fn a_document_with_no_native_namespace_has_no_native_findings() {
        let inputs = InputCatalog::with_builtins();
        assert!(findings(&inputs, &CadIr::empty()).is_empty());
    }

    #[test]
    fn validation_resource_refusal_names_the_check_stage() {
        let document = super::LoadedDocument::neutral(CadIr::empty(), 5);
        let mut policy = DecodePolicy::service();
        policy.limits.max_input_bytes = 4;
        let error = super::validate_loaded(
            &InputCatalog::with_builtins(),
            &document,
            &policy,
            super::WorkProfile::Service,
            super::GeometryFindings::All,
        )
        .expect_err("validation must admit the loaded input length");
        assert_eq!(error.exit_code(), 2);
        let report = json::to_value(error.refusal().expect("typed resource refusal").report())
            .expect("serialize resource evidence");
        assert_eq!(report["stage"], "check");
        assert_eq!(report["resource"]["dimension"], "input_bytes");
        assert_eq!(report["resource"]["operation"], "admit loaded input length");
        assert_eq!(report["resource"]["limit"], 4);
        assert_eq!(report["resource"]["used"], 0);
        assert_eq!(report["resource"]["requested"], 5);
    }

    #[test]
    fn an_unregistered_namespace_reaches_no_codec_validator() {
        let inputs = InputCatalog::with_builtins();
        let mut ir = CadIr::empty();
        let _ = ir.native.namespace_mut(cadmpeg_ir::codec_id!("absent"));
        assert!(findings(&inputs, &ir).is_empty());
    }

    #[cfg(feature = "fcstd")]
    #[test]
    fn native_validation_respects_the_consumer_even_with_no_retained_namespace() {
        use cadmpeg_core::decode::{DecodeDemand, NativeDemand};
        let inputs = InputCatalog::with_builtins();
        let validate = |ir: CadIr, native| {
            super::validate_loaded_with_demand(
                &inputs,
                &super::LoadedDocument::neutral(ir, 0),
                &DecodePolicy::service(),
                super::WorkProfile::Service,
                super::GeometryFindings::Declared,
                DecodeDemand::everything().with_native(native),
            )
            .unwrap()
        };
        let mut ir = CadIr::empty();
        ir.source = Some(
            json::from_value(cadmpeg_core::json!({
                "identity": {"kind":"unclassified", "format":"fcstd"}, "attributes": {}
            }))
            .unwrap(),
        );
        let skipped = validate(ir.clone(), NativeDemand::None);
        assert!(skipped.coverage.skipped_native.contains("fcstd"));
        let _ = ir.native.namespace_mut(cadmpeg_ir::codec_id!("fcstd"));
        let other =
            NativeDemand::Format(cadmpeg_ir::codec::FormatId::new("step").static_codec_id());
        let skipped = validate(ir.clone(), other);
        assert!(skipped.coverage.skipped_native.contains("fcstd"));
        assert!(skipped.findings.is_empty(), "{skipped:?}");
        let checked = validate(ir, NativeDemand::All);
        assert!(checked.coverage.is_complete());
        assert!(!checked.findings.is_empty());
    }

    #[cfg(feature = "fcstd")]
    #[test]
    fn a_registered_namespace_reaches_its_own_codec_validator() {
        let inputs = InputCatalog::with_builtins();
        let mut ir = CadIr::empty();
        let _ = ir.native.namespace_mut(cadmpeg_ir::codec_id!("fcstd"));
        let findings = findings(&inputs, &ir);
        assert!(!findings.is_empty());
        assert!(
            findings
                .iter()
                .any(|finding| finding.message.contains("FCStd")),
            "{findings:?}"
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let fidelity =
            cadmpeg_ir::SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]));
        let with_source = validate_native(&ctx, &inputs, &ir, Some(&fidelity)).unwrap();
        assert_eq!(with_source, findings);
    }
}
