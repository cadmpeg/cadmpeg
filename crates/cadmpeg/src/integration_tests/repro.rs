// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::topology::PcurveUse;
use cadmpeg_ir::{
    math::{Point2, Point3},
    report::check::Check,
    CadIr,
};
use cadmpeg_registry::{repro::Bundle, InputCatalog};
use clap::Parser;

#[test]
fn repro_cli_cuts_report_and_checks_normal_document_bundle() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("model.json");
    let report = directory.path().join("report.json");
    let output = directory.path().join("bundle.json");
    let mut document = cadmpeg_ir::examples::unit_cube().unwrap();
    document.geometry.points[0].set_position(Point3::new(50.0, 0.0, 0.0).try_into().unwrap());
    std::fs::write(&input, json::to_vec(&document).unwrap()).unwrap();
    let validation = cadmpeg_check::validate::validate_neutral(&document).unwrap();
    let index = validation
        .findings
        .iter()
        .position(|finding| finding.check == Check::GeometricConsistency)
        .unwrap();
    let payload = cadmpeg_core::json!({"ir_version": cadmpeg_ir::document::IR_VERSION,
        "command": "check", "input_path": input, "check_report": validation});
    std::fs::write(&report, json::to_vec(&payload).unwrap()).unwrap();
    let cli = crate::Cli::try_parse_from([
        "cadmpeg",
        "repro",
        "--report",
        report.to_str().unwrap(),
        "--finding",
        &index.to_string(),
        "-o",
        output.to_str().unwrap(),
    ])
    .unwrap();
    let crate::Command::Repro(args) = cli.command else {
        panic!("repro command expected");
    };
    crate::repro::run(&InputCatalog::with_builtins(), &args).unwrap();
    let bytes = std::fs::read(&output).unwrap();
    let bundle: Bundle = json::from_slice(&bytes).unwrap();
    let envelope: serde_json::Value = json::from_slice(&bytes).unwrap();
    let parsed: CadIr = json::from_value(envelope["document"].clone()).unwrap();
    assert!(parsed.fragment);
    assert!(envelope["metadata"]["signature"].is_object());
    assert!(envelope["document"].get("repro").is_none());
    assert!(cadmpeg_registry::repro::check(&bundle)
        .iter()
        .any(|finding| bundle.signature.reproduces(finding)));
    let fragment_report = directory.path().join("fragment-report.json");
    let cli = crate::Cli::try_parse_from([
        "cadmpeg",
        "check",
        "--fragment",
        output.to_str().unwrap(),
        "--report",
        fragment_report.to_str().unwrap(),
    ])
    .unwrap();
    let crate::Command::Check {
        fragment: true,
        report,
        ..
    } = cli.command
    else {
        panic!("fragment check expected");
    };
    let result = crate::repro::check_fragment(&output, false, report.0.as_ref(), false);
    assert_eq!(result.unwrap_err().exit_code(), 1);
    let envelope: serde_json::Value =
        json::from_slice(&std::fs::read(fragment_report).unwrap()).unwrap();
    assert_eq!(envelope["status"], "refused");
    assert_eq!(envelope["refusal"]["code"], "check_failed");
    assert!(crate::repro::run(&InputCatalog::with_builtins(), &args).is_err());
}

#[test]
fn repro_cli_nonreproducing_cut_is_written_before_optional_failure() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("model.json");
    let report = directory.path().join("report.json");
    let document = cadmpeg_ir::examples::unit_cube().unwrap();
    std::fs::write(&input, json::to_vec(&document).unwrap()).unwrap();
    let finding = cadmpeg_ir::report::check::Finding {
        entity: Some(document.geometry.bodies[0].id.to_string()),
        ..cadmpeg_ir::report::check::Finding::new(
            Check::GeometricConsistency,
            cadmpeg_ir::rule_name!("cadmpeg/test.synthetic-finding-requiring-additional-context"),
            cadmpeg_ir::report::Severity::Error,
            "synthetic finding requiring additional context".into(),
        )
    };
    let payload =
        cadmpeg_core::json!({"input_path": input, "check_report": {"findings": [finding]}});
    std::fs::write(&report, json::to_vec(&payload).unwrap()).unwrap();
    for strict in [false, true] {
        let output = directory.path().join(format!("bundle-{strict}.json"));
        let mut argv = vec![
            "cadmpeg",
            "repro",
            "--report",
            report.to_str().unwrap(),
            "--finding",
            "0",
            "-o",
            output.to_str().unwrap(),
        ];
        if strict {
            argv.push("--require-reproduction");
        }
        let cli = crate::Cli::try_parse_from(argv).unwrap();
        let crate::Command::Repro(args) = cli.command else {
            panic!("repro command expected");
        };
        assert_eq!(
            crate::repro::run(&InputCatalog::with_builtins(), &args).is_err(),
            strict
        );
        let bundle: Bundle = json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
        assert!(bundle.incomplete_reason.is_some());
        assert_eq!(bundle.document.geometry.bodies.len(), 1);
    }
}

fn holds_negative_zero(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Number(number) => number
            .as_f64()
            .is_some_and(|number| number == 0.0 && number.is_sign_negative()),
        serde_json::Value::Array(items) => items.iter().any(holds_negative_zero),
        serde_json::Value::Object(members) => members.values().any(holds_negative_zero),
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::String(_) => {
            false
        }
    }
}

#[test]
fn repro_bundle_holds_the_one_zero() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("model.json");
    let report = directory.path().join("report.json");
    let output = directory.path().join("bundle.json");
    let mut document = cadmpeg_ir::examples::unit_cube().unwrap();
    document.geometry.points[0].set_position(Point3::new(50.0, 0.0, 0.0).try_into().unwrap());
    let validation = cadmpeg_check::validate::validate_neutral(&document).unwrap();
    let finding = validation
        .findings
        .into_iter()
        .find(|finding| finding.check == Check::GeometricConsistency)
        .unwrap();
    let pcurve = cadmpeg_ir::ids::PcurveId::mint("synthetic:use:pcurve#1").unwrap();
    document.geometry.pcurves.push(Pcurve {
        id: pcurve.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
        ),
        metadata: PcurveMetadata::default(),
    });
    for coedge in &mut document.geometry.coedges {
        coedge.pcurves.push(PcurveUse {
            parameter_range: Some(DirectedParameterRange::new([-0.0, 1.0]).unwrap()),
            ..PcurveUse::new(pcurve.clone())
        });
    }
    document.finalize();
    let input_bytes = json::to_vec(&document).unwrap();
    assert!(holds_negative_zero(
        &json::from_slice(&input_bytes).unwrap()
    ));
    std::fs::write(&input, input_bytes).unwrap();
    let payload =
        cadmpeg_core::json!({"input_path": input, "check_report": {"findings": [finding]}});
    std::fs::write(&report, json::to_vec(&payload).unwrap()).unwrap();
    let cli = crate::Cli::try_parse_from([
        "cadmpeg",
        "repro",
        "--report",
        report.to_str().unwrap(),
        "--finding",
        "0",
        "-o",
        output.to_str().unwrap(),
    ])
    .unwrap();
    let crate::Command::Repro(args) = cli.command else {
        panic!("repro command expected");
    };
    crate::repro::run(&InputCatalog::with_builtins(), &args).unwrap();
    let bytes = std::fs::read(&output).unwrap();
    let bundle: Bundle = json::from_slice(&bytes).unwrap();
    assert!(bundle
        .document
        .geometry
        .coedges
        .iter()
        .flat_map(|coedge| &coedge.pcurves)
        .any(|use_| use_.parameter_range.is_some()));
    assert!(!holds_negative_zero(&json::from_slice(&bytes).unwrap()));
}

#[test]
fn a_fragment_check_refuses_the_flags_of_a_native_read() {
    for flags in [
        &["--input-format", "cadir"][..],
        &["--limits", "service"],
        &["--max-input-bytes", "4"],
        &["--no-salvage"],
        &["--container-only"],
    ] {
        let args = ["cadmpeg", "check", "--fragment", "bundle.json"];
        let error = crate::Cli::try_parse_from(args.iter().chain(flags))
            .map(|cli| format!("{:?}", cli.command))
            .expect_err(flags[0]);
        assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
    }
}

#[test]
fn repro_rejects_input_modified_after_check_report() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("model.json");
    let report = directory.path().join("report.json");
    let output = directory.path().join("bundle.json");
    let mut document = cadmpeg_ir::examples::unit_cube().unwrap();
    document.geometry.points[0].set_position(Point3::new(50.0, 0.0, 0.0).try_into().unwrap());
    std::fs::write(&input, json::to_vec(&document).unwrap()).unwrap();
    let cli = crate::Cli::try_parse_from([
        "cadmpeg",
        "check",
        input.to_str().unwrap(),
        "--report",
        report.to_str().unwrap(),
    ])
    .unwrap();
    let crate::Command::Check {
        file,
        input_args,
        decode,
        json: json_out,
        report: report_file,
        ..
    } = cli.command
    else {
        panic!("check command expected");
    };
    let catalog = InputCatalog::with_builtins();
    let check_err = crate::commands::check_cmd(
        &catalog,
        file.path(),
        input_args.input_format,
        &decode,
        json_out,
        report_file.0.as_ref(),
        false,
    )
    .unwrap_err();
    assert_eq!(check_err.exit_code(), 1);
    let validation = cadmpeg_check::validate::validate_neutral(&document).unwrap();
    let index = validation
        .findings
        .iter()
        .position(|finding| finding.check == Check::GeometricConsistency)
        .unwrap();
    let clean = cadmpeg_ir::examples::unit_cube().unwrap();
    std::fs::write(&input, json::to_vec(&clean).unwrap()).unwrap();
    let cli = crate::Cli::try_parse_from([
        "cadmpeg",
        "repro",
        "--report",
        report.to_str().unwrap(),
        "--finding",
        &index.to_string(),
        "-o",
        output.to_str().unwrap(),
    ])
    .unwrap();
    let crate::Command::Repro(args) = cli.command else {
        panic!("repro command expected");
    };
    let err = crate::repro::run(&catalog, &args).unwrap_err();
    let message = format!("{err:#}");
    assert!(
        message.contains("changed") || message.contains("digest") || message.contains("sha256"),
        "{message}"
    );
}

#[test]
fn repro_replays_forced_format_limits_no_salvage_and_container_only() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("model.json");
    let report = directory.path().join("report.json");
    let mut document = cadmpeg_ir::examples::unit_cube().unwrap();
    document.geometry.points[0].set_position(Point3::new(50.0, 0.0, 0.0).try_into().unwrap());
    std::fs::write(&input, json::to_vec(&document).unwrap()).unwrap();
    let cli = crate::Cli::try_parse_from([
        "cadmpeg",
        "check",
        input.to_str().unwrap(),
        "--input-format",
        "cadir",
        "--limits",
        "service",
        "--max-input-bytes",
        "65536",
        "--no-salvage",
        "--container-only",
        "--report",
        report.to_str().unwrap(),
    ])
    .unwrap();
    let crate::Command::Check {
        file,
        input_args,
        decode,
        json: json_out,
        report: report_file,
        ..
    } = cli.command
    else {
        panic!("check command expected");
    };
    let catalog = InputCatalog::with_builtins();
    let err = crate::commands::check_cmd(
        &catalog,
        file.path(),
        input_args.input_format,
        &decode,
        json_out,
        report_file.0.as_ref(),
        false,
    )
    .unwrap_err();
    assert_eq!(err.exit_code(), 1);
    let saved: serde_json::Value = json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert!(saved.get("input_sha256").is_some());
    assert_eq!(saved["decode_options"]["input_format"], "cadir");
    assert_eq!(saved["decode_options"]["limits"], "service");
    assert_eq!(saved["decode_options"]["max_input_bytes"], 65536);
    assert_eq!(saved["decode_options"]["no_salvage"], true);
    assert_eq!(saved["decode_options"]["container_only"], true);

    let (options, forced) = crate::repro::replay_decode_options(&saved).unwrap();
    assert_eq!(forced, Some(cadmpeg_registry::ForcedInput::Cadir));
    assert_eq!(
        options.policy.limits,
        cadmpeg_core::decode::ResourceLimits {
            max_input_bytes: 65536,
            ..cadmpeg_core::decode::ResourceLimits::service()
        }
    );
    assert!(options.strictness.pinned);
    assert_eq!(
        options.demand,
        cadmpeg_core::decode::DecodeDemand::at(cadmpeg_core::decode::DecodeDepth::Container)
    );

    if let Some(native_name) = cadmpeg_registry::input_names()
        .unwrap()
        .into_iter()
        .find(|name| *name != "cadir")
    {
        let expected = cadmpeg_registry::forced_input(native_name)
            .unwrap()
            .unwrap();
        assert_eq!(expected.name(), native_name);
        let native_report = cadmpeg_core::json!({
            "decode_options": {
                "limits": "service",
                "input_format": native_name,
            }
        });
        let (_, forced) = crate::repro::replay_decode_options(&native_report).unwrap();
        assert_eq!(forced, Some(expected));
    }
}

#[test]
fn repro_accepts_old_reports_and_refuses_explicit_nulls() {
    let old = cadmpeg_core::json!({"input_path": "model.json", "check_report": {"findings": []}});
    let (options, forced) = crate::repro::replay_decode_options(&old).unwrap();
    assert_eq!(options, cadmpeg_ir::codec::DecodeOptions::default());
    assert_eq!(forced, None);

    let minimal = cadmpeg_core::json!({"decode_options": {"limits": "desktop"}});
    let (options, forced) = crate::repro::replay_decode_options(&minimal).unwrap();
    assert_eq!(options, cadmpeg_ir::codec::DecodeOptions::default());
    assert_eq!(forced, None);

    for bad in [
        cadmpeg_core::json!({"decode_options": null}),
        cadmpeg_core::json!({"decode_options": {"limits": "desktop", "input_format": null}}),
        cadmpeg_core::json!({"decode_options": {"limits": "desktop", "max_input_bytes": null}}),
    ] {
        let err = crate::repro::replay_decode_options(&bad).unwrap_err();
        assert!(!err.to_string().is_empty(), "{bad}");
    }

    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("model.json");
    let report = directory.path().join("report.json");
    let output = directory.path().join("bundle.json");
    let mut document = cadmpeg_ir::examples::unit_cube().unwrap();
    document.geometry.points[0].set_position(Point3::new(50.0, 0.0, 0.0).try_into().unwrap());
    let validation = cadmpeg_check::validate::validate_neutral(&document).unwrap();
    let index = validation
        .findings
        .iter()
        .position(|finding| finding.check == Check::GeometricConsistency)
        .unwrap();
    std::fs::write(&input, json::to_vec(&document).unwrap()).unwrap();
    let payload = cadmpeg_core::json!({
        "input_path": input,
        "input_sha256": null,
        "check_report": validation
    });
    std::fs::write(&report, json::to_vec(&payload).unwrap()).unwrap();
    let cli = crate::Cli::try_parse_from([
        "cadmpeg",
        "repro",
        "--report",
        report.to_str().unwrap(),
        "--finding",
        &index.to_string(),
        "-o",
        output.to_str().unwrap(),
    ])
    .unwrap();
    let crate::Command::Repro(args) = cli.command else {
        panic!("repro command expected");
    };
    let err = crate::repro::run(&InputCatalog::with_builtins(), &args).unwrap_err();
    assert!(format!("{err:#}").contains("input_sha256"), "{err:#}");
}
