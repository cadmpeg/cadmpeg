// SPDX-License-Identifier: Apache-2.0
//! The lenient probes read an absent key as `None`, so a key that a writer
//! renames would leave the views without a message. This test reads what the
//! writers write and asserts that each key of each probe is found.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cadmpeg_core::serde_erase::json;
use cadmpeg_core::target::{TargetCatalog, TargetRefusal};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::check::ValidationReport;
use cadmpeg_ir::report::decode::DecodeReport;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::{CadIr, DecodeSidecar};
use cadmpeg_registry::InputCatalog;
use clap::Parser;
use serde::de::value::{MapDeserializer, SeqDeserializer};
use serde::de::{Deserialize, Deserializer, IntoDeserializer, Visitor};
use serde_json::Value;

use crate::application::artifact_store::{FileDestination, ReportDestination};
use crate::application::document::LoadReports;
use crate::application::refusal::ConversionRefusal;
use crate::query::lowering::LoweringProbe;
use crate::query::{
    CadirProbe, ExportReportProbe, KindProbe, LoadReportProbe, ReportProbe, SidecarProbe,
};
use crate::reporting::{
    write_payload_report, CommandReportBody, Outputs, ReportCommand, WrittenOutput,
};

/// Each key of each probe that was read, and whether some object held it.
type Keys = RefCell<BTreeMap<(&'static str, &'static str), bool>>;

/// Reads a value and records which keys each probe looks for.
#[derive(Clone, Copy)]
struct Recorder<'a> {
    value: &'a Value,
    keys: &'a Keys,
}

impl<'de> IntoDeserializer<'de, serde_json::Error> for Recorder<'de> {
    type Deserializer = Self;

    fn into_deserializer(self) -> Self {
        self
    }
}

impl<'de> Deserializer<'de> for Recorder<'de> {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        let below = move |value| Self { value, ..self };
        match self.value {
            Value::Array(items) => visitor.visit_seq(SeqDeserializer::new(items.iter().map(below))),
            Value::Object(fields) => {
                let fields = fields.iter();
                let fields = fields.map(|(key, value)| (key.as_str(), below(value)));
                visitor.visit_map(MapDeserializer::new(fields))
            }
            scalar => scalar.deserialize_any(visitor),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        if self.value.is_null() {
            visitor.visit_none()
        } else {
            visitor.visit_some(self)
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if name.ends_with("Probe") {
            let mut keys = self.keys.borrow_mut();
            for field in fields {
                let held = self.value.get(field).is_some_and(|value| !value.is_null());
                *keys.entry((name, field)).or_default() |= held;
            }
        }
        self.deserialize_any(visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.value.deserialize_enum(name, variants, visitor)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        unit unit_struct seq tuple tuple_struct map identifier ignored_any
    }
}

fn read<'a, T: Deserialize<'a>>(value: &'a Value, keys: &'a Keys) -> T {
    T::deserialize(Recorder { value, keys }).unwrap()
}

fn typed<T: serde::de::DeserializeOwned>(value: Value) -> T {
    json::from_value(value).unwrap()
}

/// The arguments `T` of a command line that states none.
fn defaults<T: clap::Args>() -> T {
    #[derive(Parser)]
    struct Line<T: clap::Args> {
        #[command(flatten)]
        args: T,
    }
    Line::parse_from(["cadmpeg"]).args
}

/// The report that `write` writes to the destination it is given.
fn written(write: impl FnOnce(&ReportDestination)) -> Value {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("report.json");
    write(&ReportDestination::File(FileDestination::new(
        path.clone(),
        false,
    )));
    json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn command(body: CommandReportBody<'_>) -> Value {
    written(|report| {
        write_payload_report(
            Path::new("part.source"),
            Some(report),
            ReportCommand::Convert,
            &body.payload(),
            None,
        )
        .unwrap();
    })
}

fn dialects() -> Value {
    cadmpeg_core::json!({
        "primary": {
            "dialect": "f3d:archive-2",
            "declared": {"manifest_version": "2"},
            "admission": {"kind": "admitted"}
        },
        "extra": []
    })
}

fn losses() -> [LossNote; 2] {
    typed(cadmpeg_core::json!([
        {
            "code": {"kind": "shared", "value": {"kind": "pcurve_omitted"}},
            "severity": "warning",
            "message": "shared"
        },
        {
            "code": {"kind": "namespaced", "value": {
                "namespace": "test", "code": "body.omitted", "kind": "pcurve_omitted"
            }},
            "severity": "error",
            "message": "namespaced",
            "count": 2,
            "entity": "test:model:body#1"
        }
    ]))
}

fn decode_report(identity: &Value) -> DecodeReport {
    typed(cadmpeg_core::json!({
        "identity": identity,
        "transfer": {"kind": "design", "geometry_transferred": true},
        "coverage": {"streams": 1},
        "losses": losses(),
        "notes": [],
        "transfer_ledger": {"entries": []}
    }))
}

fn check_report() -> ValidationReport {
    typed(cadmpeg_core::json!({
        "entity_counts": {},
        "findings": [{
            "check": "identity",
            "rule": "identity.duplicate-id",
            "severity": "error",
            "message": "duplicate id",
            "entity": "test:model:body#1",
            "related": []
        }],
        "coverage": {
            "excluded_classes": ["design"],
            "omitted": ["unknown-product"],
            "skipped_native": ["f3d"]
        }
    }))
}

fn export_report(identity: &Value) -> ExportReport {
    let feature = |key| format!("test:design:feature#{key}");
    let mut report = cadmpeg_core::json!({
        "identity": identity,
        "census": {"basis": "ir_arenas", "counts": {}},
        "write_path": {"kind": "synthesized", "fidelity": {"kind": "not_provided"}},
        "losses": losses(),
        "notes": []
    });
    if identity["kind"] == "native" {
        report["lowering"] = cadmpeg_core::json!({
            "features": [{
                "source_feature": feature("1"),
                "source_name": "Pad",
                "source_operation": {"kind": "typed", "value": "extrude"},
                "outcome": "frozen",
                "target_features": ["Pad"]
            }],
            "freeze_boundaries": [{
                "trigger_feature": feature("1"),
                "boundary_targets": ["Pad"],
                "frozen_features": [feature("1")],
                "severed_parameters": ["test:design:parameter#1"],
                "severed_features": [feature("2")],
                "live_downstream_features": [feature("3")]
            }]
        });
    }
    typed(report)
}

/// A cube beside a body without faces, whose volume nothing states.
fn document() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut bare = ir.geometry.bodies[0].clone();
    bare.id = BodyId::try_from("test:model:body#bare".to_owned()).unwrap();
    ir.geometry.bodies.push(bare);
    ir.source = Some(typed(cadmpeg_core::json!({
        "identity": {"kind": "unclassified", "format": "step"},
        "attributes": {}
    })));
    ir.finalize();
    ir
}

/// The reports of the commands that share the body of `convert`.
fn command_reports() -> [(Value, &'static [&'static str]); 6] {
    let classified = decode_report(&cadmpeg_core::json!({
        "kind": "classified", "dialects": dialects()
    }));
    let unclassified = decode_report(&cadmpeg_core::json!({
        "kind": "unclassified", "format": "step"
    }));
    let [stale, _] = losses();
    let load = LoadReports {
        decode_report: Some(&classified),
        read_report: Some(&unclassified),
        sidecar_stale: Some(&stale),
        simulation: None,
    };
    let check = check_report();
    let native = export_report(&cadmpeg_core::json!({"kind": "native", "target": "step:ap214"}));
    let cadir = export_report(&cadmpeg_core::json!({"kind": "cadir"}));
    let planned = ["part.step".to_owned()];
    let no_files: [WrittenOutput; 0] = [];
    let dialect = ConversionRefusal::unsupported_dialect(Box::new(typed(dialects())), "no reader");
    let target = ConversionRefusal::UnsupportedTarget {
        refusal: Box::new(TargetRefusal::unknown_explicit(
            "missing",
            TargetCatalog::empty("test"),
        )),
        decode_report: None,
        validation: None,
    };
    let ambiguous = ConversionRefusal::AmbiguousInput {
        confidence: cadmpeg_ir::codec::Confidence::Low,
        candidates: vec![
            cadmpeg_ir::format_id!("f3d"),
            cadmpeg_ir::format_id!("fcstd"),
        ],
        message: "ambiguous low-confidence input format: f3d, fcstd; pass --input-format".into(),
    };
    let unregistered = ConversionRefusal::UnregisteredInputFormat {
        format: cadmpeg_ir::format_id!("step"),
        message: "forced input format step is not in this catalog; pass --input-format".into(),
    };
    [
        (
            command(CommandReportBody::Ok {
                load,
                check_report: Some(&check),
                export: Some(&native),
                dry_run: true,
                outputs: Outputs::Planned(&planned),
                edit: Some(&cadmpeg_core::json!({"set": ["width"]})),
            }),
            &[],
        ),
        (
            command(CommandReportBody::Ok {
                load,
                check_report: None,
                export: Some(&cadir),
                dry_run: false,
                outputs: Outputs::Written(&no_files),
                edit: None,
            }),
            &["written_outputs"],
        ),
        (
            command(CommandReportBody::Refused(&dialect, None, false)),
            &[],
        ),
        (
            command(CommandReportBody::Refused(&target, None, false)),
            &[],
        ),
        (
            command(CommandReportBody::Refused(&ambiguous, None, false)),
            &[],
        ),
        (
            command(CommandReportBody::Refused(&unregistered, None, false)),
            &[],
        ),
    ]
}

/// The reports of the commands that have a body of their own.
fn own_reports(cadir: &str) -> [(Value, &'static [&'static str]); 3] {
    let inputs = InputCatalog::with_builtins();
    let directory = tempfile::tempdir().unwrap();
    let document = directory.path().join("part.cadir.json");
    std::fs::write(&document, cadir).unwrap();
    let native = directory.path().join("part.igs");
    let bytes = include_bytes!("../../../tests/fixtures/measure/measure_implicit_outer_plane.igs");
    std::fs::write(&native, bytes).unwrap();
    let side = crate::commands::DiffInput {
        path: &document,
        forced: None,
    };
    [
        (
            written(|report| {
                let limits = cadmpeg_core::decode::ResourceLimits::desktop();
                crate::commands::inspect(&inputs, &native, None, false, Some(report), limits)
                    .unwrap();
            }),
            &["selection"],
        ),
        (
            written(|report| {
                let output = crate::commands::DiffOutput {
                    json: false,
                    geometry: None,
                    design: false,
                };
                crate::commands::diff(&inputs, side, side, &defaults(), output, Some(report))
                    .unwrap();
            }),
            &["diff", "different", "source_fidelity", "verdict"],
        ),
        (
            written(|report| {
                let command = crate::measure::MeasureCommand {
                    path: &document,
                    selection: &defaults(),
                    output: crate::measure::Output::Text,
                    report: Some(report),
                    forced: None,
                    options: cadmpeg_ir::DecodeOptions::default(),
                    profile: cadmpeg_measure::WorkProfile::Desktop,
                    density: None,
                    mesh: false,
                    chord: None,
                    angle: None,
                    reject_empty: false,
                    history: &defaults(),
                    verbose: false,
                };
                crate::measure::measure(&inputs, &command).unwrap();
            }),
            &[],
        ),
    ]
}

/// The sections of `report` that hold something. serde reads a type with a
/// flattened field as a map, so [`Recorder`] does not see these keys.
fn sections(report: ReportProbe, unread: &[&str]) -> [(&'static str, bool); 9] {
    let ReportProbe {
        command: _,
        status: _,
        load: _,
        generator,
        refusal,
        summary,
        inputs,
        check_report,
        export,
        measure,
        dry_run,
        planned_outputs,
        edit,
        other_sections,
    } = report;
    let mut expected = BTreeSet::from(["ir_version"]);
    expected.extend(unread);
    let others = other_sections.keys().map(String::as_str);
    assert_eq!(others.collect::<BTreeSet<_>>(), expected);
    assert!(generator.is_some());
    if let Some(document) = measure.as_ref().and_then(|body| body.document.as_ref()) {
        assert!(document.unavailable.values().any(|codes| !codes.is_empty()));
    }
    [
        ("refusal", refusal.is_some()),
        ("summary", summary.is_some()),
        ("inputs", !inputs.is_empty()),
        ("check_report", check_report.is_some()),
        ("export", export.is_some()),
        ("measure", measure.is_some()),
        ("dry_run", dry_run.is_some()),
        ("planned_outputs", planned_outputs.is_some()),
        ("edit", edit.is_some()),
    ]
}

#[test]
fn every_key_of_a_probe_is_one_that_a_writer_writes() {
    let keys = Keys::default();
    let ir = document();
    let cadir = ir.to_canonical_json().unwrap();
    let sidecar = DecodeSidecar::bind_sha256(
        Sha256Digest::digest(cadir.as_bytes()),
        decode_report(&cadmpeg_core::json!({"kind": "unclassified", "format": "step"})),
        crate::test_support::source_fidelity(&[]),
    );
    let sidecar: Value = json::to_value(&sidecar).unwrap();
    let document: Value = json::to_value(&ir).unwrap();
    read::<KindProbe>(&sidecar, &keys);
    read::<SidecarProbe>(&sidecar, &keys);
    read::<KindProbe>(&document, &keys);
    read::<CadirProbe>(&document, &keys);

    let reports = command_reports().into_iter().chain(own_reports(&cadir));
    let reports = reports.collect::<Vec<_>>();
    let mut held = BTreeMap::new();
    for (report, unread) in &reports {
        read::<KindProbe>(report, &keys);
        read::<LoadReportProbe>(report, &keys);
        if !report["export"].is_null() {
            read::<ExportReportProbe>(&report["export"], &keys);
        }
        if !report["export"]["lowering"].is_null() {
            read::<LoweringProbe>(&report["export"]["lowering"], &keys);
        }
        for (section, some) in sections(read(report, &keys), unread) {
            *held.entry(("ReportProbe", section)).or_default() |= some;
        }
    }

    held.extend(keys.into_inner());
    let missing = held.into_iter().filter(|(_, held)| !held);
    assert_eq!(missing.map(|(key, _)| key).collect::<Vec<_>>(), []);
}

#[test]
fn a_severity_prints_the_name_that_reports_state() {
    for severity in [
        Severity::Info,
        Severity::Warning,
        Severity::Error,
        Severity::Blocking,
    ] {
        assert_eq!(json::to_value(severity).unwrap(), severity.to_string());
    }
}
