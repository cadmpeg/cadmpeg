// SPDX-License-Identifier: Apache-2.0
use super::{fidelity, report, DecodeSidecar, Sha256Digest};
use crate::source_fidelity::SidecarReport;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json as erased_json;

fn sidecar() -> DecodeSidecar {
    DecodeSidecar::bind_sha256(Sha256Digest::digest(b"cadir"), report(), fidelity())
}

#[test]
fn unread_reports_preserve_objects_and_fidelity() {
    let original = sidecar();
    let wire = erased_json::to_value(&original).unwrap();
    for report in [
        {
            let mut r = wire["report"].clone();
            r["future"] = json!(true);
            r
        },
        {
            let mut r = wire["report"].clone();
            r["identity"]["kind"] = json!("future");
            r
        },
        {
            let mut r = wire["report"].clone();
            r["transfer"]["kind"] = json!("future");
            r
        },
        {
            let mut r = wire["report"].clone();
            r["losses"] = json!(5);
            r
        },
        {
            let mut r = wire["report"].clone();
            r["losses"] = json!([{ "code": {"kind": "shared", "value": {"kind": "future"}}, "severity": "warning", "message": "future" }]);
            r
        },
    ] {
        let mut changed = wire.clone();
        changed["report"] = report.clone();
        let (read, notes) = DecodeSidecar::read(&changed.to_string()).unwrap();
        assert!(matches!(read.report, SidecarReport::Unread(_)));
        assert_eq!(read.fidelity, original.fidelity);
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code,
            crate::source_fidelity::sidecar_report_unread_kind()
        );
        let (again, _) = DecodeSidecar::read(&read.to_canonical_json().unwrap()).unwrap();
        assert_eq!(erased_json::to_value(again).unwrap()["report"], report);
    }
    let text = original.to_canonical_json().unwrap();
    let (read, notes) = DecodeSidecar::read(&text).unwrap();
    assert!(matches!(read.report, SidecarReport::Read(_)));
    assert!(notes.is_empty());
    assert_eq!(read.to_canonical_json().unwrap(), text);

    let mut new_code = wire;
    new_code["report"]["losses"] = json!([{ "code": {"kind": "namespaced", "value": {"namespace": "test", "code": "future.code", "kind": "pcurve_omitted"}}, "severity": "warning", "message": "future" }]);
    let (read, notes) = DecodeSidecar::read(&new_code.to_string()).unwrap();
    assert!(matches!(read.report, SidecarReport::Read(_)));
    assert!(notes.is_empty());
}

#[test]
fn sidecar_rejects_damage_and_discards_unknown_root_members() {
    let wire = erased_json::to_value(sidecar()).unwrap();
    let mut missing = wire.clone();
    missing.as_object_mut().unwrap().remove("report");
    assert!(DecodeSidecar::read(&missing.to_string()).is_err());
    let mut scalar = wire.clone();
    scalar["report"] = json!(5);
    assert!(DecodeSidecar::read(&scalar.to_string()).is_err());
    let mut extra = wire.clone();
    extra["future"] = json!({"value": 1});
    let (read, notes) = DecodeSidecar::read(&extra.to_string()).unwrap();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].code.to_string().contains("member.ignored"));
    assert!(erased_json::to_value(read).unwrap().get("future").is_none());
    let text = wire.to_string();
    let duplicate_root = text.replacen('{', "{\"future\":1,\"future\":2,", 1);
    assert!(DecodeSidecar::read(&duplicate_root).is_err());
    let duplicate_report = text.replace(
        &wire["report"].to_string(),
        "{\"a\":{\"b\":{\"x\":1,\"x\":2}}}",
    );
    assert!(DecodeSidecar::read(&duplicate_report).is_err());
    let nested = format!("{}0{}", "[".repeat(128), "]".repeat(128));
    for key in ["report", "future"] {
        let deep = text.replacen('{', &format!("{{\"{key}\":{nested},"), 1);
        assert!(DecodeSidecar::read(&deep).is_err());
    }
    let mut version = wire;
    version["ir_version"] = json!("13");
    version["fidelity"] = json!({"future": true});
    assert!(DecodeSidecar::read(&version.to_string())
        .unwrap_err()
        .to_string()
        .contains("\"13\""));
}

#[test]
fn fidelity_rejects_unknown_variants_and_preserves_open_maps() {
    let mut source = fidelity();
    source
        .insert_retained_record(super::id("new"), super::record(b"source"))
        .unwrap();
    let mut wire = erased_json::to_value(DecodeSidecar::bind_sha256(
        Sha256Digest::digest(b"cadir"),
        report(),
        source,
    ))
    .unwrap();
    wire["fidelity"]["codec_digests"]["future"] = json!(Sha256Digest::digest(b"codec"));
    let (read, notes) = DecodeSidecar::read(&wire.to_string()).unwrap();
    assert!(notes.is_empty());
    let written: serde_json::Value =
        serde_json::from_str(&read.to_canonical_json().unwrap()).unwrap();
    assert_eq!(written["fidelity"], wire["fidelity"]);
    let record = "synthetic:source:record#new";
    for (pointer, value) in [
        (
            format!("/fidelity/retained_records/{record}/bytes/kind"),
            json!("future"),
        ),
        (
            format!("/fidelity/retained_records/{record}/untyped"),
            json!(["future"]),
        ),
    ] {
        let mut changed = wire.clone();
        *changed.pointer_mut(&pointer).unwrap() = value;
        let (read, notes) = DecodeSidecar::read(&changed.to_string()).unwrap();
        assert!(read.fidelity.is_none());
        assert!(read.to_canonical_json().is_err());
        assert_eq!(
            notes[0].code,
            crate::source_fidelity::sidecar_fidelity_unread_kind()
        );
    }
    for note in [
        json!({"kind":"future"}),
        json!({"kind":"entity","entity":"future","fields":{}}),
    ] {
        let mut changed = wire.clone();
        changed["fidelity"]["annotations"]["exactness"][record] = note;
        let (read, notes) = DecodeSidecar::read(&changed.to_string()).unwrap();
        assert!(read.fidelity.is_none());
        assert_eq!(
            notes[0].code,
            crate::source_fidelity::sidecar_fidelity_unread_kind()
        );
    }
}
