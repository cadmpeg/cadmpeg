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

    use cadmpeg_core::decode::DecodePolicy;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::CadIr;
    use cadmpeg_registry::InputCatalog;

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
        let _ = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("fcstd"));
        let other = NativeDemand::Format(cadmpeg_ir::format_id!("step").static_codec_id());
        let skipped = validate(ir.clone(), other);
        assert!(skipped.coverage.skipped_native.contains("fcstd"));
        assert!(skipped.findings.is_empty(), "{skipped:?}");
        let checked = validate(ir, NativeDemand::All);
        assert!(checked.coverage.is_complete());
        assert!(!checked.findings.is_empty());
    }
}
