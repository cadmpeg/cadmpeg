use crate::test_support::{
    cube_with_unreadable_point, source_fidelity, two_file_assembly, write_sidecar,
};

use std::path::Path;
#[cfg(feature = "fcstd")]
use std::path::PathBuf;

#[cfg(any(feature = "usd", feature = "xt"))]
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::CadIr;
use cadmpeg_registry::Format;

use crate::application::document::LoadedDocument;
#[cfg(any(feature = "step", feature = "rhino"))]
use crate::application::refusal::ConversionRefusal;

#[cfg(feature = "step")]
use super::export_target;
use super::{
    DestinationPolicy, PreparedConversion, ResolvedDestination, StrictnessFlags, TargetSelection,
    Validation,
};
#[cfg(any(feature = "step", feature = "rhino"))]
use super::{LossyFloor, LossyScope};

#[cfg(any(feature = "step", feature = "rhino"))]
const EXPORT_LOSSY: StrictnessFlags = StrictnessFlags {
    reject_errors: false,
    reject_empty: false,
    reject_lossy: Some(LossyScope::Export),
    lossy_floor: LossyFloor::Info,
    no_salvage: false,
};

#[cfg(any(feature = "fcstd", feature = "step"))]
fn reject_errors(reject: bool) -> StrictnessFlags {
    StrictnessFlags {
        reject_errors: reject,
        ..StrictnessFlags::default()
    }
}

#[cfg(any(feature = "fcstd", feature = "step"))]
fn complete(validation: &mut Validation) -> &mut cadmpeg_ir::report::check::ValidationReport {
    match validation {
        Validation::Complete(report) => report,
        Validation::Incomplete(reason) => panic!("the check did not run to its end: {reason}"),
    }
}

#[cfg(feature = "fcstd")]
fn record_invalid_count(rejection: &cadmpeg_ir::codec::write::StrictWriteRejection) -> usize {
    use cadmpeg_ir::report::strictness::code_name;
    rejection
        .report()
        .losses
        .iter()
        .filter(|loss| code_name(&loss.code) == "export:record.invalid")
        .count()
}

#[test]
fn native_conversion_requests_only_the_writers_namespace() {
    use cadmpeg_core::decode::NativeDemand;
    let target = |format| super::export_target(TargetSelection::new(format, None)).demand();
    assert_eq!(target(Format::Cadir).native(), NativeDemand::All);
    #[cfg(feature = "fcstd")]
    {
        let demand = target(Format::Fcstd);
        assert!(demand.wants_native("fcstd"));
        assert!(!demand.wants_native("f3d"));
    }
    #[cfg(feature = "usd")]
    assert_eq!(target(Format::Usd).native(), NativeDemand::None);
}

fn prepared(
    ir: CadIr,
    format: Format,
    encoder: Box<dyn Encoder>,
    flags: StrictnessFlags,
) -> PreparedConversion {
    let validation =
        cadmpeg_check::validate::validate_neutral(&ir).expect("validate the neutral model");
    PreparedConversion {
        document: LoadedDocument::neutral(ir, 0),
        validation: Validation::Complete(validation),
        encoder,
        selection: TargetSelection::new(format, None),
        assets: crate::loader::companions::Directory::beside(Path::new("input")),
        destination: ResolvedDestination::Stdout,
        allow_binary_stdout: false,
        spool: None,
        write_strictness: flags.write(),
        missing_states: cadmpeg_ir::codec::write::MissingStateForm::GeometryTrue,
        limits: cadmpeg_core::decode::ResourceLimits::desktop(),
    }
}

#[cfg(feature = "step")]
fn step_ir_with_unrepresentable_native_content() -> CadIr {
    let mut ir = CadIr::empty();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("asm_histories"),
            vec![cadmpeg_ir::NativeRecord::new(
                cadmpeg_ir::ids::Identity::new("f3d:test:asm-history#0").expect("valid identity"),
                serde_json::Map::default(),
            )
            .expect("valid native identity")],
        );
    ir.finalize();
    ir
}

#[cfg(feature = "step")]
#[test]
fn step_export_losses_are_rejected_by_the_shared_plan_gate() {
    let conversion = prepared(
        step_ir_with_unrepresentable_native_content(),
        Format::Step,
        Box::new(cadmpeg_codec_step::StepCodec::default()),
        EXPORT_LOSSY,
    );
    let Err(error) = conversion.plan() else {
        panic!("the plan loss must refuse");
    };
    let refusal = error
        .refusal()
        .expect("the shared gate returns a typed refusal");
    assert!(
        matches!(refusal, ConversionRefusal::StrictExportRejected { .. }),
        "{refusal:?}"
    );
    let message = refusal.evidence().message;
    assert!(
        message.contains("the write's strictness refuses"),
        "{message}"
    );
    let report = refusal
        .evidence()
        .reports
        .export
        .expect("the refusal retains the completed export plan report");
    assert!(
        report.losses.iter().any(
            |loss| loss.code.to_string() == "export/native.records-omitted"
                && loss.message.ends_with(
                    "of `f3d` arena `asm_histories` which the STEP writer does not write"
                )
                && loss.count == Some(1)
        ),
        "{:?}",
        report.losses
    );
}

/// A Rhino write omits model arenas it cannot represent, such as physical
/// materials. The wrapper charges that omission as an export loss, so the
/// shared gate refuses it.
#[cfg(feature = "rhino")]
#[test]
fn rhino_omitted_model_arena_is_rejected_by_the_shared_plan_gate() {
    let mut ir = CadIr::empty();
    ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
        cadmpeg_ir::ids::PointId::mint("cadir:model:point#pin").expect("identity grammar"),
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
            .expect("finite position"),
        None,
    ));
    ir.model
        .physical_materials
        .push(cadmpeg_ir::physics::PhysicalMaterial {
            name: Some("Steel".into()),
            ..cadmpeg_ir::physics::PhysicalMaterial::new(
                cadmpeg_ir::ids::PhysicalMaterialId::mint("cadir:model:physical-material#steel")
                    .expect("valid identity"),
            )
        });
    let conversion = prepared(
        ir,
        Format::Rhino,
        Box::new(cadmpeg_codec_rhino::RhinoCodec),
        EXPORT_LOSSY,
    );
    let Err(error) = conversion.plan() else {
        panic!("the omitted physical material must refuse");
    };
    let refusal = error
        .refusal()
        .expect("the shared gate returns a typed refusal");
    let ConversionRefusal::StrictExportRejected { rejection, .. } = refusal else {
        panic!("{refusal:?}");
    };
    let export_report = rejection.report();
    assert!(
        export_report
            .losses
            .iter()
            .any(|loss| loss.message.contains("model arena `physical_materials`")),
        "{:?}",
        export_report.losses
    );
}

struct NotImplementedEncoder;

impl cadmpeg_ir::codec::write::EncoderBackend for NotImplementedEncoder {
    const FORMAT: cadmpeg_ir::ids::FormatId = cadmpeg_ir::format_id!("notimplementedtest");
    const NAME: &'static str = "test";
    const DEMAND: cadmpeg_core::decode::DecodeDemand =
        cadmpeg_core::decode::DecodeDemand::at(cadmpeg_core::decode::DecodeDepth::Design);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: cadmpeg_ir::codec::write::EditSupport =
        cadmpeg_ir::codec::write::EditSupport::EvaluatedOnly;
    type Target = cadmpeg_ir::codec::write::target::DialectFree;
    const TARGET: Self::Target = cadmpeg_ir::codec::write::target::DialectFree;

    fn plan_resolved(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        _input: EncodeInput<'_>,
        _target: (),
    ) -> Result<cadmpeg_ir::codec::write::ExportBody, cadmpeg_core::CodecError> {
        Err(cadmpeg_core::CodecError::NotImplemented(
            "writer path is not implemented".into(),
        ))
    }
}

#[test]
fn a_writer_failure_is_a_typed_plan_refusal_with_the_completed_reports() {
    let conversion = prepared(
        CadIr::empty(),
        Format::Cadir,
        Box::new(NotImplementedEncoder),
        StrictnessFlags::default(),
    );
    let Err(error) = conversion.plan() else {
        panic!("the writer fails");
    };
    let refusal = error.refusal().expect("a writer failure is a refusal");
    let report = cadmpeg_core::serde_erase::json::to_value(refusal.report()).unwrap();
    assert_eq!(report["code"], "encode_failed");
    assert_eq!(report["stage"], "plan");
    assert!(
        report["message"]
            .as_str()
            .unwrap()
            .contains("writer path is not implemented"),
        "{report}"
    );
    assert!(refusal.evidence().reports.check.is_some());
    assert_eq!(error.exit_code(), 2);
}

#[cfg(feature = "fcstd")]
fn checked_design_history() -> (LoadedDocument, cadmpeg_ir::report::check::ValidationReport) {
    let inputs = cadmpeg_registry::InputCatalog::with_builtins();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/design_history.FCStd");
    let options = cadmpeg_ir::codec::DecodeOptions::default();
    let document = crate::loader::load_artifact(&inputs, &path, &options, None)
        .expect("load the FreeCAD design-history fixture");
    let validation = crate::application::validators::validate_loaded(
        &inputs,
        &document,
        &options.policy,
        cadmpeg_measure::WorkProfile::Desktop,
        cadmpeg_registry::GeometryFindings::All,
    )
    .expect("validate the FreeCAD design-history fixture");
    assert_eq!(validation.error_count(), 0, "{validation:?}");
    (document, validation)
}

#[cfg(all(feature = "fcstd", feature = "step"))]
fn prepare_cadir_for_step(ir: &CadIr, path: &Path, reject_errors: bool) -> PreparedConversion {
    use cadmpeg_ir::codec::write::CadirEncoder;
    use cadmpeg_ir::codec::DecodeOptions;
    use cadmpeg_registry::InputCatalog;

    CadirEncoder
        .plan(EncodeInput::new(ir, None))
        .expect("plan the mutated CADIR document")
        .write_to(&mut std::fs::File::create(path).expect("create CADIR input"))
        .expect("write the mutated CADIR document");
    prepare(
        &InputCatalog::with_builtins(),
        &super::SourceRequest {
            path,
            forced: None,
            options: DecodeOptions::default(),
            work: cadmpeg_measure::WorkProfile::Desktop,
            geometry: cadmpeg_registry::GeometryFindings::Declared,
        },
        export_target(TargetSelection::new(Format::Step, None)),
        &super::ConversionPolicy {
            strictness: self::reject_errors(reject_errors),
            missing_states: cadmpeg_ir::codec::write::MissingStateForm::GeometryTrue,
            simulation: None,
            destination: DestinationPolicy::Stdout {
                allow_binary: false,
            },
            dry_run: false,
        },
    )
    .expect("prepare must retain validation errors for the export plan gate")
}

#[cfg(all(feature = "fcstd", feature = "step"))]
#[test]
fn a_design_arena_error_does_not_refuse_a_step_export_under_reject_errors() {
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::schema::ArenaRecord;

    let (mut document, _) = checked_design_history();
    let parameter_id = document.ir.design.parameters[0].id.to_string();
    document.ir.design.parameters[0].scope =
        ProductDefinitionId::mint("fcstd:test:definition#missing")
            .expect("valid absent definition identity");
    let directory = tempfile::tempdir().expect("temporary CADIR directory");
    let conversion =
        prepare_cadir_for_step(&document.ir, &directory.path().join("design.json"), true);
    let planned = conversion.plan().expect("STEP drops the design arenas");
    let report = planned
        .prepared()
        .validation
        .report()
        .expect("the check runs to its end");
    let design = &document.ir.design;
    let mut design_records = std::collections::BTreeSet::new();
    macro_rules! add_design_records {
        ($($arena:ident),+ $(,)?) => {
            $(design_records.extend(design.$arena.iter().map(ArenaRecord::record_identity));)+
        };
    }
    add_design_records!(
        scopes,
        containers,
        features,
        sketches,
        sketch_entities,
        sketch_constraints,
        spatial_sketches,
        spatial_sketch_entities,
        spatial_sketch_constraints,
        parameters,
        spreadsheets,
        sheet_metal_rules,
        programs,
        configurations,
        arrangements,
        publications,
        evaluations,
    );
    assert!(
        report.findings.iter().any(|finding| {
            finding.severity >= Severity::Error
                && finding.entity.as_deref() == Some(parameter_id.as_str())
        }),
        "{report:?}"
    );
    assert!(
        report
            .findings
            .iter()
            .filter(|finding| finding.severity >= Severity::Error)
            .all(|finding| finding
                .entity
                .as_deref()
                .is_some_and(|id| design_records.contains(id))),
        "{report:?}"
    );
    assert_eq!(planned.carried_errors(), 0);
}

#[cfg(all(feature = "fcstd", feature = "step"))]
#[test]
fn a_brep_error_refuses_a_step_export_under_reject_errors() {
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::report::Severity;

    let (mut document, _) = checked_design_history();
    let face_id = document.ir.geometry.faces[0].id.to_string();
    document.ir.geometry.faces[0].surface =
        SurfaceId::mint("fcstd:test:surface#missing").expect("valid absent surface identity");
    let directory = tempfile::tempdir().expect("temporary CADIR directory");
    let conversion =
        prepare_cadir_for_step(&document.ir, &directory.path().join("brep.json"), true);
    let Err(error) = conversion.plan() else {
        panic!("STEP must refuse an error in the B-rep it writes");
    };
    let Some(ConversionRefusal::StrictExportRejected {
        validation: Some(validation),
        rejection,
        ..
    }) = error.refusal()
    else {
        panic!("expected a strict export refusal, got {error:?}");
    };
    let carried = record_invalid_count(rejection);
    assert!(carried >= 1);
    assert_eq!(carried, validation.error_count());
    assert!(
        validation.findings.iter().any(|finding| {
            finding.severity >= Severity::Error
                && finding.entity.as_deref() == Some(face_id.as_str())
        }),
        "{validation:?}"
    );
    assert!(
        validation
            .findings
            .iter()
            .filter(|finding| finding.severity >= Severity::Error)
            .all(|finding| finding.entity.as_deref().is_none_or(|id| {
                document
                    .ir
                    .geometry
                    .faces
                    .iter()
                    .any(|face| face.id.as_str() == id)
                    || document
                        .ir
                        .geometry
                        .surfaces
                        .iter()
                        .any(|surface| surface.id.as_str() == id)
            })),
        "{validation:?}"
    );
}

#[cfg(all(feature = "fcstd", feature = "step"))]
#[test]
fn an_error_without_an_entity_refuses_a_step_export_under_reject_errors() {
    use cadmpeg_ir::report::{
        check::{Check, Finding},
        Severity,
    };

    let (document, _) = checked_design_history();
    let feature_id = document.ir.design.features[0].id.to_string();
    for include_design_error in [false, true] {
        let mut conversion = prepared(
            document.ir.clone(),
            Format::Step,
            export_target(TargetSelection::new(Format::Step, None)).encoder,
            reject_errors(true),
        );
        let validation = complete(&mut conversion.validation);
        assert_eq!(validation.error_count(), 0);
        validation.findings.push(Finding::new(
            Check::Counts,
            cadmpeg_ir::rule_name!("cadmpeg/test.synthetic-document-wide-error"),
            Severity::Error,
            "synthetic document-wide error".into(),
        ));
        if include_design_error {
            validation.findings.push(Finding {
                entity: Some(feature_id.clone()),
                ..Finding::new(
                    Check::Counts,
                    cadmpeg_ir::rule_name!("cadmpeg/test.synthetic-design-error"),
                    Severity::Error,
                    "synthetic design error".into(),
                )
            });
        }
        let Err(error) = conversion.plan() else {
            panic!("an unlocated error must refuse the export");
        };
        let Some(ConversionRefusal::StrictExportRejected { rejection, .. }) = error.refusal()
        else {
            panic!("expected a strict export refusal, got {error:?}");
        };
        assert_eq!(record_invalid_count(rejection), 1, "{error:?}");
        assert!(
            rejection
                .loss()
                .message
                .contains("cadmpeg/test.synthetic-document-wide-error"),
            "{error}"
        );
    }
}

#[cfg(feature = "fcstd")]
#[test]
fn a_design_arena_error_refuses_a_freecad_round_trip_under_reject_errors() {
    use crate::application::refusal::ConversionRefusal;
    use cadmpeg_ir::report::{
        check::{Check, Finding},
        Severity,
    };

    for inject_error in [false, true] {
        let (document, validation) = checked_design_history();
        let feature_id = document.ir.design.features[0].id.to_string();
        let target = super::export_target(TargetSelection::new(Format::Fcstd, None));
        let mut conversion = PreparedConversion {
            document,
            validation: Validation::Complete(validation),
            encoder: target.encoder,
            selection: target.selection,
            assets: crate::loader::companions::Directory::beside(Path::new("input")),
            destination: ResolvedDestination::File(PathBuf::from("out.fcstd")),
            allow_binary_stdout: false,
            spool: None,
            write_strictness: reject_errors(true).write(),
            missing_states: cadmpeg_ir::codec::write::MissingStateForm::GeometryTrue,
            limits: cadmpeg_core::decode::ResourceLimits::desktop(),
        };
        if inject_error {
            complete(&mut conversion.validation).findings.push(Finding {
                entity: Some(feature_id.clone()),
                ..Finding::new(
                    Check::Counts,
                    cadmpeg_ir::rule_name!("cadmpeg/test.synthetic-design-error"),
                    Severity::Error,
                    "synthetic design error".into(),
                )
            });
            let Err(error) = conversion.plan() else {
                panic!("FreeCAD carries design errors through complete coverage");
            };
            let Some(ConversionRefusal::StrictExportRejected { rejection, .. }) = error.refusal()
            else {
                panic!("expected a strict export refusal, got {error:?}");
            };
            assert_eq!(record_invalid_count(rejection), 1, "{error:?}");
        } else {
            let planned = conversion
                .plan()
                .expect("the unchanged FreeCAD fixture must plan");
            assert_eq!(planned.carried_errors(), 0);
        }
    }
}

#[cfg(feature = "step")]
#[test]
fn an_f3d_native_design_record_error_does_not_refuse_a_step_export_under_reject_errors() {
    use cadmpeg_ir::report::{
        check::{Check, Finding},
        Severity,
    };

    let mut conversion = prepared(
        step_ir_with_unrepresentable_native_content(),
        Format::Step,
        export_target(TargetSelection::new(Format::Step, None)).encoder,
        reject_errors(true),
    );
    let validation = complete(&mut conversion.validation);
    assert_eq!(validation.error_count(), 0);
    let finding = Finding {
        entity: Some("f3d:test:asm-history#0".into()),
        ..Finding::new(
            Check::Counts,
            cadmpeg_ir::rule_name!("cadmpeg/test.synthetic-native-design-record-error"),
            Severity::Error,
            "synthetic native design record error".into(),
        )
    };
    validation.findings.push(finding.clone());
    let planned = conversion
        .plan()
        .expect("STEP drops the foreign native namespace");
    assert_eq!(planned.carried_errors(), 0);
    assert!(planned
        .prepared()
        .validation
        .report()
        .expect("the check runs to its end")
        .findings
        .contains(&finding));
}

#[cfg(feature = "usd")]
#[test]
fn an_output_extension_that_names_a_dialect_selects_it() {
    let package = Some(Path::new("assembly.usdz"));
    let inferred = TargetSelection::resolve(None, package).expect("format from the extension");
    assert_eq!(inferred.format, Format::Usd);
    assert_eq!(inferred.request(), TargetRequest::Explicit("usd:usdz"));
    let format_only = TargetSelection::resolve(Some("usd"), package).expect("format resolves");
    assert_eq!(format_only.request(), TargetRequest::Explicit("usd:usdz"));
    let explicit =
        TargetSelection::resolve(Some("usd:usda-1.0"), package).expect("dialect resolves");
    assert_eq!(explicit.request(), TargetRequest::Explicit("usda-1.0"));
    let layer = TargetSelection::resolve(None, Some(Path::new("assembly.usda")))
        .expect("format from the extension");
    assert_eq!(layer.request(), TargetRequest::Unnamed);
    let binary = TargetSelection::resolve(None, Some(Path::new("assembly.usdc")))
        .expect("format from the extension");
    assert_eq!(binary.request(), TargetRequest::Explicit("usd:usdc-0.8.0"));
}

fn sidecar_keys_of_cadir_write(
    path: &Path,
    ir: &CadIr,
    origin: &crate::application::document::LoadOrigin,
    fidelity: Option<&cadmpeg_ir::SourceFidelity>,
) -> Vec<String> {
    use cadmpeg_ir::codec::write::CadirEncoder;
    let spool = super::PayloadSpool::beside(path).unwrap();
    let plan = CadirEncoder
        .plan(EncodeInput::new(ir, fidelity).with_spool(&spool))
        .unwrap();
    super::emit_export_plan(
        plan,
        Format::Cadir,
        &ResolvedDestination::File(path.to_owned()),
        origin,
    )
    .unwrap();
    let sidecar = cadmpeg_ir::DecodeSidecar::read(
        &std::fs::read_to_string(cadmpeg_ir::decode_sidecar_path(path).unwrap()).unwrap(),
    )
    .map(|(sidecar, _)| sidecar)
    .unwrap();
    let mut keys: Vec<String> = sidecar
        .fidelity
        .as_ref()
        .unwrap()
        .annotations
        .provenance
        .keys()
        .map(|key| key.as_str().to_owned())
        .collect();
    keys.sort_unstable();
    keys
}

/// The sidecar of a CADIR document written from a read that gave up a record
/// holds no annotation of the record or of a record dropped with it (§3.3).
#[test]
fn the_sidecar_of_a_document_written_after_a_give_up_names_no_removed_record() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("part.cadir.json");
    let (text, given_up, kept) = cube_with_unreadable_point();
    std::fs::write(&input, &text).unwrap();
    write_sidecar(&input, &text, source_fidelity(&[&given_up, &kept]));
    let loaded = crate::loader::load_artifact(
        &cadmpeg_registry::InputCatalog::with_builtins(),
        &input,
        &cadmpeg_ir::codec::DecodeOptions::default(),
        Some(cadmpeg_registry::ForcedInput::Cadir),
    )
    .unwrap();

    let keys = sidecar_keys_of_cadir_write(
        &directory.path().join("written.cadir.json"),
        &loaded.ir,
        &loaded.origin,
        loaded.fidelity(),
    );

    assert_eq!(keys, [kept]);
}

#[test]
fn dry_run_prepare_of_cadir_creates_no_spool_file() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let input = directory.path().join("input.cadir.json");
    std::fs::write(
        &input,
        CadIr::empty()
            .to_canonical_json()
            .expect("empty CADIR serializes"),
    )
    .expect("write the CADIR input");
    let output = directory.path().join("out.cadir.json");
    let selection = TargetSelection::resolve(Some("cadir"), Some(&output)).expect("select CADIR");
    let prepared = prepare(
        &cadmpeg_registry::InputCatalog::with_builtins(),
        &super::SourceRequest {
            path: &input,
            forced: None,
            options: cadmpeg_ir::codec::DecodeOptions::default(),
            work: cadmpeg_measure::WorkProfile::Desktop,
            geometry: cadmpeg_registry::GeometryFindings::Declared,
        },
        super::export_target(selection),
        &super::ConversionPolicy {
            strictness: StrictnessFlags::default(),
            missing_states: cadmpeg_ir::codec::write::MissingStateForm::GeometryTrue,
            simulation: None,
            destination: DestinationPolicy::File(
                crate::application::artifact_store::FileDestination {
                    path: output.clone(),
                    overwrite: false,
                },
            ),
            dry_run: true,
        },
    )
    .expect("prepare a dry-run");
    let mut names = std::fs::read_dir(directory.path())
        .expect("read the temporary directory")
        .map(|entry| entry.expect("directory entry").file_name())
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(names, vec![std::ffi::OsString::from("input.cadir.json")]);
    assert!(matches!(
        prepared.destination,
        ResolvedDestination::File(ref path) if path == &output
    ));
    assert!(prepared.spool.is_none());
}

/// Each CADIR write of a decoded file saves the document it holds, edited or
/// not, and states the digest of the file it saved.
#[cfg(feature = "fcstd")]
#[test]
fn a_cadir_write_of_a_decode_states_the_digest_of_the_file_it_saves() {
    use crate::application::artifact_store::FileDestination;
    use crate::application::document::DocumentEdit;

    let inputs = cadmpeg_registry::InputCatalog::with_builtins();
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures/design_history.FCStd");
    let source = super::SourceRequest {
        path: &input,
        forced: None,
        options: cadmpeg_ir::codec::DecodeOptions::default(),
        work: cadmpeg_measure::WorkProfile::Desktop,
        geometry: cadmpeg_registry::GeometryFindings::Declared,
    };
    let directory = tempfile::tempdir().expect("temporary directory");
    let open = |name: &str| {
        let policy = super::ConversionPolicy {
            strictness: StrictnessFlags::default(),
            missing_states: cadmpeg_ir::codec::write::MissingStateForm::GeometryTrue,
            simulation: None,
            destination: DestinationPolicy::File(FileDestination {
                path: directory.path().join(name),
                overwrite: false,
            }),
            dry_run: false,
        };
        let target = super::export_target(TargetSelection::new(Format::Cadir, None));
        let opened = super::open_conversion(&inputs, &source, &target, &policy)
            .expect("open the FreeCAD design-history fixture");
        (opened, target, policy)
    };
    let convert = |(opened, target, policy)| {
        super::prepare_opened(opened, &inputs, &source, target, &policy)
            .expect("prepare the CADIR export")
            .plan()
            .expect("plan the CADIR export")
            .write()
            .expect("write the CADIR export")
    };
    let check = |emission: super::ExportEmission, document: &CadIr| {
        let super::EmittedArtifact::File { written, .. } = emission.artifact else {
            panic!("the export writes a file");
        };
        let [file] = written.as_slice() else {
            panic!("the export writes one file");
        };
        let saved = std::fs::read(&file.path).expect("read the saved file");
        assert_eq!(
            file.sha256,
            cadmpeg_ir::hash::digest::Sha256Digest::digest(&saved)
        );
        let mut expected = document.to_canonical_json().expect("the document's JSON");
        expected.push('\n');
        assert!(saved == expected.as_bytes(), "{}", file.path.display());
    };

    let (opened, _, _) = open("decoded.cadir.json");
    let decoded = opened.document.ir.clone();
    let (_, emission) = opened
        .emit_cadir(cadmpeg_core::decode::ResourceLimits::desktop())
        .expect("write the decoded document");
    check(emission, &decoded);

    check(convert(open("converted.cadir.json")), &decoded);

    let (mut opened, target, policy) = open("edited.cadir.json");
    let mut edited = decoded.clone();
    edited.geometry.bodies[0].name = Some("edited".into());
    assert_ne!(edited, decoded);
    opened
        .document
        .replace_edited(edited.clone(), DocumentEdit::Recorded);
    check(convert((opened, target, policy)), &edited);
}

struct PerFile;

impl cadmpeg_ir::codec::write::EncoderBackend for PerFile {
    const FORMAT: cadmpeg_ir::ids::FormatId = cadmpeg_ir::format_id!("cadir");
    const NAME: &'static str = "CADIR";
    const DEMAND: cadmpeg_core::decode::DecodeDemand =
        cadmpeg_core::decode::DecodeDemand::at(cadmpeg_core::decode::DecodeDepth::Design);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: cadmpeg_ir::codec::write::EditSupport =
        cadmpeg_ir::codec::write::EditSupport::EvaluatedOnly;
    const DEFINITION_PER_FILE: bool = true;
    type Target = cadmpeg_ir::codec::write::target::DialectFree;
    const TARGET: Self::Target = cadmpeg_ir::codec::write::target::DialectFree;

    fn plan_resolved(
        &self,
        _: &cadmpeg_core::decode::DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        _: cadmpeg_ir::codec::write::EncodeInput<'_>,
        (): (),
    ) -> Result<cadmpeg_ir::codec::write::ExportBody, cadmpeg_core::CodecError> {
        Err(cadmpeg_core::CodecError::malformed(
            "the test encoder does not plan",
        ))
    }
}

#[test]
fn an_encode_set_to_standard_output_asks_for_a_file_name() {
    let mut conversion = prepared(
        two_file_assembly(),
        Format::Cadir,
        Box::new(PerFile),
        StrictnessFlags::default(),
    );
    conversion.destination = ResolvedDestination::Stdout;
    let error = conversion.output_names().unwrap_err();
    assert_eq!(
        error.to_string(),
        "the cadir encode writes 2 files, and standard output takes one; name an output file"
    );
}

fn prepare(
    inputs: &cadmpeg_registry::InputCatalog,
    source: &super::SourceRequest<'_>,
    target: super::ExportTarget,
    policy: &super::ConversionPolicy,
) -> Result<PreparedConversion, crate::application::refusal::ApplicationError> {
    let opened = super::open_conversion(inputs, source, &target, policy)?;
    super::prepare_opened(opened, inputs, source, target, policy)
}

#[cfg(feature = "xt")]
#[test]
fn a_read_only_output_extension_names_the_written_extension() {
    for (path, ext) in [("part.x_t", ".x_t"), ("part.xmt_txt", ".xmt_txt")] {
        let error = TargetSelection::resolve(None, Some(Path::new(path)))
            .expect_err("text Parasolid transmit extension is not a written extension");
        let message = error.to_string();
        assert!(message.contains(&format!("reads {ext} as xt")), "{message}");
        assert!(message.contains("only as .x_b, .xmt_bin"), "{message}");
        assert!(message.contains("--to xt"), "{message}");
    }
    for path in ["part.x_b", "part.xmt_bin", "PART.XMT_BIN"] {
        let selection = TargetSelection::resolve(None, Some(Path::new(path)))
            .expect("binary Parasolid transmit extension infers xt");
        assert_eq!(selection.format, Format::Xt);
        assert_eq!(selection.request(), TargetRequest::Unnamed);
    }
}
