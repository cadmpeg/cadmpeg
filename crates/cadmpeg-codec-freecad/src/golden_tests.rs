// SPDX-License-Identifier: Apache-2.0
//! Golden snapshot harness for `inspect` and `decode` over the committed
//! fixtures.
//!
//! `corpus/freecad_fcstd/fixtures/*.FCStd` are the frozen inputs. This harness
//! never writes them. `UPDATE_GOLDEN=1` rewrites the goldens under
//! `tests/golden/` whose own comparison fails, and nothing else.
//!
//! `tests/golden/inspect/` pins the container summary and
//! `tests/golden/decode/` pins the decoded document: the IR, the decode
//! report's losses, and source fidelity.

use cadmpeg_core::serde_erase::json;

use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::Path;

use cadmpeg_codec_step::StepCodec;
use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::compare::texts_agree;
use cadmpeg_test_support::golden::{
    snapshot_text, Branch, Harness, NATIVE_ELISION_KEY, NATIVE_ELISION_MARKER,
};

use super::FcstdCodec;

/// Extension of the committed fixture inputs.
const FIXTURE_EXTENSION: &str = "FCStd";

/// Crate-relative regeneration hint used in every failure message.
const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-freecad golden";

/// The `FreeCAD` goldens have no `tests/golden/fixtures/` tree. Their inputs are
/// the charter fixtures under `corpus/freecad_fcstd/fixtures/`, one `.FCStd` per
/// golden basename.
fn harness() -> Harness {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the crate manifest sits two levels below the repository root")
        .join("corpus/freecad_fcstd/fixtures");
    Harness::new(env!("CARGO_MANIFEST_DIR"), FIXTURE_EXTENSION, REGENERATE)
        .with_fixture_dir(fixtures)
}

/// The branches this codec pins, in golden-directory order.
fn branches() -> [Branch; 3] {
    [
        Branch::named("inspect", inspect_snapshot),
        Branch::named("decode", decode_snapshot),
        Branch::named("encode", encode_snapshot),
    ]
}

/// Serializes one container summary. An inspect error is frozen too: refusing a
/// container is contract-relevant behavior, so this never panics on codec
/// output.
fn inspect_snapshot(bytes: &[u8]) -> String {
    let value = match FcstdCodec.inspect(&mut Cursor::new(bytes), &InspectOptions::default()) {
        Ok(summary) => json::to_value(&summary).expect("serialize inspect summary"),
        Err(error) => cadmpeg_core::json!({ "inspect_error": error.to_string() }),
    };
    snapshot_text(&value)
}

/// Serializes one decoded document: the IR, the decode report, and source
/// fidelity. A decode error is frozen too. Native arenas state their
/// populations and either their records or a digest of those records.
///
/// The native block is replaced before the authoring-path walk, so that walk
/// descends only what the snapshot keeps. The digest reads the typed arenas, so
/// it is unaffected by either step.
fn decode_snapshot(bytes: &[u8]) -> String {
    decode_snapshot_from(crate::test_support::cached_full_decode(bytes))
}

fn decode_snapshot_uncached(bytes: &[u8]) -> String {
    let fresh = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .map(std::sync::Arc::new)
        .map_err(|error| error.to_string());
    decode_snapshot_from(fresh)
}

fn decode_snapshot_from(
    decoded: Result<std::sync::Arc<cadmpeg_ir::codec::DecodeResult>, String>,
) -> String {
    let value = match decoded {
        Ok(result) => {
            let mut ir = json::to_value(result.ir()).expect("serialize ir");
            if let Some(native) = ir.get_mut("native") {
                *native = elided_native(&result.ir().native);
            }
            elide_authoring_paths(&mut ir);
            cadmpeg_core::json!({
                "ir": ir,
                "report": json::to_value(result.report()).expect("serialize report"),
                "source_fidelity": cadmpeg_test_support::golden::fidelity_snapshot(result.ir(), result.source_fidelity()),
            })
        }
        Err(error) => cadmpeg_core::json!({ "decode_error": error }),
    };
    snapshot_text(&value)
}

/// Prefix of an elided string leaf. A source property whose value is an
/// absolute filesystem path from the machine that authored the fixture is
/// corpus content that must not be checked in; the digest still pins the
/// decoded value.
const ELIDED_PATH_PREFIX: &str = "__elided_authoring_path_sha256:";

/// Pins authoring paths by digest in string leaves.
fn elide_authoring_paths(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => {
            if carries_authoring_path(text) {
                *text = format!(
                    "{ELIDED_PATH_PREFIX}{}",
                    cadmpeg_ir::hash::sha256_hex(text.as_bytes())
                );
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                elide_authoring_paths(item);
            }
        }
        serde_json::Value::Object(fields) => {
            for field in fields.values_mut() {
                elide_authoring_paths(field);
            }
        }
        _ => {}
    }
}

fn carries_authoring_path(text: &str) -> bool {
    const ROOTS: [&str; 5] = ["/home/", "/Users/", "/root/", "/work/", "/side"];
    for root in ROOTS {
        for (index, _) in text.match_indices(root) {
            let preceding = text[..index].chars().next_back();
            if preceding.is_none_or(|character| !character.is_alphanumeric()) {
                return true;
            }
        }
    }
    let bytes = text.as_bytes();
    bytes.windows(3).enumerate().any(|(index, window)| {
        let standalone = index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
        standalone
            && window[0].is_ascii_alphabetic()
            && window[1] == b':'
            && matches!(window[2], b'\\' | b'/')
    })
}

#[test]
fn authoring_path_detection() {
    for root in [
        "/home/",
        "/Users/",
        "/root/",
        "/work/",
        "/side",
        concat!("/side", "2/"),
    ] {
        let path = format!("{root}synthetic/template.svg");
        assert!(carries_authoring_path(&path), "{path}");
        assert!(carries_authoring_path(&format!("<File name=\"{path}\"/>")));
        assert!(!carries_authoring_path(&format!(
            "https://example.invalid{path}"
        )));
    }
    for path in [
        r"C:\synthetic\template.svg",
        "D:/synthetic/template.svg",
        "<File name=\"E:/synthetic/template.svg\"/>",
    ] {
        assert!(carries_authoring_path(path), "{path}");
    }
    for text in [
        "techdraw-template.svg",
        "cc0_template.svg",
        "templates/frame.svg",
        "42",
        "",
    ] {
        assert!(!carries_authoring_path(text), "{text}");
    }
}

#[test]
fn authoring_path_elision() {
    let path = format!("{}synthetic/template.svg", "/work/");
    let mut value = cadmpeg_core::json!({
        "nested": [{"path": path}, "cc0_template.svg", 42, null, true],
        "relative": "techdraw-template.svg",
        "url": "https://example.invalid/work/synthetic/template.svg",
    });
    let mut expected = value.clone();
    expected["nested"][0]["path"] = cadmpeg_core::json!(format!(
        "{ELIDED_PATH_PREFIX}{}",
        cadmpeg_ir::hash::sha256_hex(path.as_bytes())
    ));
    elide_authoring_paths(&mut value);
    assert_eq!(value, expected);
    elide_authoring_paths(&mut value);
    assert_eq!(value, expected);
}

/// The block the decode snapshot writes in place of the native arenas.
///
/// [`NATIVE_ELISION_KEY`] states what the block stands for, and the
/// `cadmpeg-ir` golden sweep reads that key to recognise an elided document.
/// `__arena_counts` states each arena's population, which a reviewer reads
/// directly. `__arena_sha256` carries one digest per arena over the canonical
/// JSON a CADIR document writes for that arena's records. `__arena_values` pins
/// attachment and product-node records directly so calculated frames use the
/// numeric comparison tolerance across platform math libraries.
///
/// The digest is per arena, not one over the whole namespace, so a drifted
/// record names the arena it sits in. The digest and value maps cover every
/// arena named in the count map. Their union covers every record byte the
/// whole-namespace digest covered, since the arena and namespace names are the
/// keys the golden prints.
fn elided_native(native: &cadmpeg_ir::Native) -> serde_json::Value {
    let mut counts = serde_json::Map::new();
    let mut digests = serde_json::Map::new();
    let mut values = serde_json::Map::new();
    for (format, namespace) in native.iter_any() {
        let mut namespace_counts = serde_json::Map::new();
        let mut namespace_digests = serde_json::Map::new();
        let mut namespace_values = serde_json::Map::new();
        for (arena, records) in namespace.arenas() {
            namespace_counts.insert(arena.to_string(), cadmpeg_core::json!(records.len()));
            if matches!(arena.as_str(), "attachments" | "product_nodes") && !records.is_empty() {
                namespace_values.insert(arena.to_string(), cadmpeg_core::json!(records));
                continue;
            }
            namespace_digests.insert(
                arena.to_string(),
                cadmpeg_core::json!(cadmpeg_ir::hash::canonical_json_sha256(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    records
                )
                .expect("the native records state canonical JSON")),
            );
        }
        counts.insert(format.to_string(), namespace_counts.into());
        digests.insert(format.to_string(), namespace_digests.into());
        if !namespace_values.is_empty() {
            values.insert(format.to_string(), namespace_values.into());
        }
    }
    let mut block = serde_json::Map::new();
    block.insert(
        NATIVE_ELISION_KEY.to_owned(),
        cadmpeg_core::json!(if values.is_empty() {
            NATIVE_ELISION_MARKER
        } else {
            "attachment and product-node records are pinned directly; remaining native arena values are omitted and pinned by a digest over their canonical JSON"
        }),
    );
    block.insert("__arena_counts".to_owned(), counts.into());
    block.insert("__arena_sha256".to_owned(), digests.into());
    if !values.is_empty() {
        block.insert("__arena_values".to_owned(), values.into());
    }
    block.into()
}

/// Serializes one re-encoded document by archive membership: entry names in
/// write order, plus length and digest of each decompressed payload.
///
/// Digests cover decompressed payloads; ZIP bytes depend on the deflate library.
///
/// # Panics
///
/// Panics when a produced archive is not a readable ZIP.
fn encode_snapshot(bytes: &[u8]) -> String {
    let value = match encode_from_cached(bytes) {
        Ok((report, archive)) => {
            cadmpeg_core::json!({
                "entries": archive_entries(&archive),
                "report": json::to_value(&report).expect("serialize export report"),
            })
        }
        Err(error) => cadmpeg_core::json!({ "encode_error": error }),
    };
    snapshot_text(&value)
}

/// Encodes the cached decoded document for `bytes`, returning the export report
/// and the produced archive, or the first refusal as text.
fn encode_from_cached(
    bytes: &[u8],
) -> Result<(cadmpeg_ir::report::export::ExportReport, Vec<u8>), String> {
    let decoded = crate::test_support::cached_full_decode(bytes)?;
    let mut produced = Vec::new();
    let report = Encoder::plan(
        &FcstdCodec,
        EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())),
    )
    .and_then(|plan| plan.write_to(&mut produced))
    .map_err(|error| error.to_string())?;
    Ok((report, produced))
}

/// Lists an archive's entries in stored order with each decompressed payload's
/// length and digest.
///
/// # Panics
///
/// Panics when the bytes are not a readable ZIP or an entry cannot be inflated.
fn archive_entries(archive: &[u8]) -> serde_json::Value {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive))
        .expect("the FCStd writer produced a readable ZIP");
    let entries = (0..zip.len())
        .map(|index| {
            let mut entry = zip.by_index(index).expect("archive entry");
            let name = entry.name().expect("entry name").into_owned();
            let mut payload = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut payload)
                .unwrap_or_else(|error| panic!("inflate {name}: {error}"));
            cadmpeg_core::json!({
                "name": name,
                "payload_len": payload.len(),
                "payload_sha256": cadmpeg_ir::hash::sha256_hex(&payload),
            })
        })
        .collect::<Vec<_>>();
    serde_json::Value::Array(entries)
}

/// Every committed golden still matches what the codec produces.
#[test]
fn golden_snapshots_hold() {
    harness().check(&branches());
}

/// Putting the same bytes through a branch twice produces identical text.
#[test]
fn golden_inspect_is_deterministic() {
    harness().check_determinism(&[Branch::named("inspect", inspect_snapshot)]);
}

macro_rules! golden_determinism {
    ($($name:ident: $partition:expr, $kind:literal, $first:ident, $snapshot:ident),+ $(,)?) => {
        $(#[test] fn $name() { check_determinism_partition($partition, $kind, $first, $snapshot); })+
    };
}

golden_determinism! {
    golden_decode_is_deterministic_0: 0, "decode", decode_snapshot, decode_snapshot_uncached,
    golden_decode_is_deterministic_1: 1, "decode", decode_snapshot, decode_snapshot_uncached,
    golden_decode_is_deterministic_2: 2, "decode", decode_snapshot, decode_snapshot_uncached,
    golden_decode_is_deterministic_3: 3, "decode", decode_snapshot, decode_snapshot_uncached,
    golden_encode_is_deterministic_0: 0, "encode", raw_encode, raw_encode,
    golden_encode_is_deterministic_1: 1, "encode", raw_encode, raw_encode,
    golden_encode_is_deterministic_2: 2, "encode", raw_encode, raw_encode,
    golden_encode_is_deterministic_3: 3, "encode", raw_encode, raw_encode,
}

fn raw_encode(bytes: &[u8]) -> Result<(serde_json::Value, Vec<u8>), String> {
    encode_from_cached(bytes).map(|(report, archive)| {
        (
            json::to_value(&report).expect("serialize export report"),
            archive,
        )
    })
}

fn check_determinism_partition<T: PartialEq>(
    partition: usize,
    kind: &'static str,
    first: fn(&[u8]) -> T,
    snapshot: fn(&[u8]) -> T,
) {
    let harness = harness();
    let inputs: Vec<_> = harness
        .fixture_inputs()
        .into_iter()
        .enumerate()
        .filter_map(|(index, input)| (index % 4 == partition).then_some(input))
        .collect();
    for (name, bytes) in &inputs {
        assert!(
            first(bytes) == snapshot(bytes),
            "fixture `{name}`: nondeterministic {kind}"
        );
    }
}

/// Serializes what one fixture exports as, or the refusal the export reports.
///
/// Pins STEP output by content for this crate's fixtures. Export errors are
/// frozen too.
fn step_snapshot(bytes: &[u8]) -> String {
    let decoded = match crate::test_support::cached_full_decode(bytes) {
        Ok(decoded) => decoded,
        Err(error) => return format!("decode_error: {error}\n"),
    };
    let mut exported = Vec::new();
    match Encoder::plan(
        &StepCodec::default(),
        EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())),
    )
    .and_then(|plan| plan.write_to(&mut exported))
    {
        Ok(_) => String::from_utf8(exported).expect("the STEP writer produces UTF-8"),
        Err(error) => format!("export_error: {error}\n"),
    }
}

/// Compares two STEP texts, holding structure exact and numbers to a tolerance.
///
/// # Errors
///
/// Returns a description locating the first line that disagrees.
fn step_texts_agree(expected: &str, actual: &str) -> Result<(), String> {
    let expected = expected.replace("\r\n", "\n");
    let actual = actual.replace("\r\n", "\n");
    if expected == actual {
        return Ok(());
    }
    let mut expected_lines = expected.lines();
    let mut actual_lines = actual.lines();
    let mut line = 0usize;
    loop {
        line += 1;
        match (expected_lines.next(), actual_lines.next()) {
            (None, None) => return Ok(()),
            (Some(left), Some(right)) if lines_agree(left, right) => {}
            (left, right) => {
                return Err(format!(
                    "at line {line}\n    golden: {}\n    actual: {}",
                    left.unwrap_or("<end of file>"),
                    right.unwrap_or("<end of file>")
                ));
            }
        }
    }
}

/// Whether two STEP lines agree, tolerating only platform-scale numeric drift.
fn lines_agree(left: &str, right: &str) -> bool {
    texts_agree(left, right)
}

/// Compares every fixture's STEP export against `tests/golden/step/`.
///
/// Under `update` a golden this comparison rejects is rewritten; one it accepts
/// keeps its committed text, because these exports carry numbers the comparison
/// holds only to a tolerance and a verbatim rewrite moves their last place.
fn check_step_branch(update: bool) -> Vec<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/step");
    let mut failures = Vec::new();
    let mut produced = BTreeSet::new();
    for (name, bytes) in harness().fixture_inputs() {
        let actual = step_snapshot(&bytes);
        let path = dir.join(format!("{name}.step"));
        produced.insert(format!("{name}.step"));
        let failure = match std::fs::read_to_string(&path) {
            Ok(expected) => step_texts_agree(&expected, &actual).err().map(|mismatch| {
                format!(
                    "fixture `{name}`: STEP export diverged from {}\n    {mismatch}",
                    path.display()
                )
            }),
            Err(error) => Some(format!(
                "fixture `{name}`: cannot read {} ({error}); regenerate with `{REGENERATE}`",
                path.display()
            )),
        };
        let Some(failure) = failure else { continue };
        if update {
            std::fs::write(&path, actual.as_bytes())
                .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
        } else {
            failures.push(failure);
        }
    }
    for orphan in std::fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        .map(|entry| entry.expect("directory entry").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !produced.contains(name))
    {
        failures.push(format!(
            "golden `{orphan}` under {} has no fixture behind it; delete the golden or restore the input",
            dir.display()
        ));
    }
    failures
}

/// Every committed STEP golden still matches what the export produces.
#[test]
fn step_goldens_hold() {
    let failures = check_step_branch(std::env::var_os("UPDATE_GOLDEN").is_some());
    assert!(
        failures.is_empty(),
        "{} STEP golden(s) drifted; if the change is intended regenerate with `{REGENERATE}` and review the diff:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// Exporting the same document twice produces identical text.
#[test]
fn step_output_is_deterministic() {
    for (name, bytes) in harness().fixture_inputs() {
        assert!(
            step_snapshot(&bytes) == step_snapshot(&bytes),
            "fixture `{name}`: two STEP exports in one process disagree"
        );
    }
}

mod step_comparison {
    use super::step_texts_agree;

    /// The two values one exported vector carries with and without a one
    /// unit-in-the-last-place perturbation of every libm transcendental.
    const LINUX_VECTOR: &str = "#95 = VECTOR('',#37,0.8823529411764706);\n";
    const PERTURBED_VECTOR: &str = "#95 = VECTOR('',#37,0.8823529411764707);\n";

    #[test]
    fn last_place_disagreement_agrees() {
        assert!(step_texts_agree(LINUX_VECTOR, PERTURBED_VECTOR).is_ok());
    }

    #[test]
    fn tiny_signed_residual_agrees() {
        let positive = "#329 = DIRECTION('',(1.,0.,0.0000000000000002));\n";
        let negative = "#329 = DIRECTION('',(1.,0.,-0.0000000000000002));\n";
        assert!(step_texts_agree(positive, negative).is_ok());
    }

    #[test]
    fn a_moved_instance_reference_disagrees() {
        let moved = "#95 = VECTOR('',#38,0.8823529411764706);\n";
        assert!(step_texts_agree(LINUX_VECTOR, moved).is_err());
    }

    #[test]
    fn a_renumbered_record_disagrees() {
        let moved = "#96 = VECTOR('',#37,0.8823529411764706);\n";
        assert!(step_texts_agree(LINUX_VECTOR, moved).is_err());
    }

    #[test]
    fn a_different_entity_disagrees() {
        let moved = "#95 = DIRECTION('',#37,0.8823529411764706);\n";
        assert!(step_texts_agree(LINUX_VECTOR, moved).is_err());
    }

    #[test]
    fn a_sign_flip_disagrees() {
        let moved = "#95 = VECTOR('',#37,-0.8823529411764706);\n";
        assert!(step_texts_agree(LINUX_VECTOR, moved).is_err());
    }

    #[test]
    fn a_change_above_the_tolerance_disagrees() {
        let moved = "#95 = VECTOR('',#37,0.8823539411764706);\n";
        let error = step_texts_agree(LINUX_VECTOR, moved)
            .expect_err("a change above the tolerance must be reported");
        assert!(error.contains("at line 1"), "{error}");
    }

    #[test]
    fn a_dropped_record_disagrees() {
        assert!(step_texts_agree(&format!("{LINUX_VECTOR}#96 = X();\n"), LINUX_VECTOR).is_err());
    }
}

mod native_elision {
    use super::elided_native;
    use cadmpeg_core::serde_erase::json;

    /// One record under `id` whose only codec-owned member is `name`.
    fn named_record(id: &str, name: &str) -> cadmpeg_ir::NativeRecord {
        let mut fields = serde_json::Map::new();
        fields.insert("name".to_owned(), cadmpeg_core::json!(name));
        cadmpeg_ir::NativeRecord::new(
            cadmpeg_ir::ids::Identity::new(id).expect("valid identity"),
            fields,
        )
        .expect("a well-formed native record")
    }

    /// One namespace holding one record whose only codec-owned member is `name`.
    fn one_object_native(name: &str) -> cadmpeg_ir::Native {
        let mut native = cadmpeg_ir::Native::default();
        native
            .namespace_any_mut(cadmpeg_ir::codec_id!("fcstd"))
            .arenas_mut()
            .insert(
                cadmpeg_core::nonblank_literal!("objects"),
                vec![named_record("fcstd:native:object#Box", name)],
            );
        native
    }

    /// The same namespace with a second arena, so a test can state which arena
    /// a drift reaches.
    fn two_arena_native(object_name: &str, property_name: &str) -> cadmpeg_ir::Native {
        let mut native = one_object_native(object_name);
        native
            .namespace_any_mut(cadmpeg_ir::codec_id!("fcstd"))
            .arenas_mut()
            .insert(
                cadmpeg_core::nonblank_literal!("properties"),
                vec![named_record("fcstd:native:property#Length", property_name)],
            );
        native
    }

    /// The digest one arena carries in the written block.
    fn arena_digest(block: &serde_json::Value, arena: &str) -> serde_json::Value {
        block["__arena_sha256"]["fcstd"][arena].clone()
    }

    /// What the digest read before it read the records: each arena's name, its
    /// population and its sorted record identities. This is the control: a
    /// digest over it alone cannot separate two records that differ in any
    /// other member.
    fn identity_shape(native: &cadmpeg_ir::Native) -> serde_json::Value {
        let mut shape = serde_json::Map::new();
        for (format, namespace) in native.iter_any() {
            let mut arenas = serde_json::Map::new();
            for (arena, records) in namespace.arenas() {
                let mut ids = records
                    .iter()
                    .map(|record| record.id().to_owned())
                    .collect::<Vec<_>>();
                ids.sort_unstable();
                arenas.insert(
                    arena.to_string(),
                    cadmpeg_core::json!({ "count": records.len(), "ids": ids }),
                );
            }
            shape.insert(format.to_string(), serde_json::Value::Object(arenas));
        }
        serde_json::Value::Object(shape)
    }

    #[test]
    fn a_changed_non_id_member_moves_the_digest() {
        let (before, after) = (one_object_native("Box"), one_object_native("Cube"));
        assert_eq!(
            identity_shape(&before),
            identity_shape(&after),
            "the two documents must hold the same arena, population and identity"
        );
        let (before, after) = (elided_native(&before), elided_native(&after));
        assert_eq!(before["__arena_counts"], after["__arena_counts"]);
        assert!(
            arena_digest(&before, "objects") != arena_digest(&after, "objects"),
            "the digest must state a member other than the record identity"
        );
    }

    #[test]
    fn a_drift_moves_only_the_digest_of_its_own_arena() {
        let before = elided_native(&two_arena_native("Box", "Length"));
        let after = elided_native(&two_arena_native("Box", "Width"));
        assert_eq!(
            arena_digest(&before, "objects"),
            arena_digest(&after, "objects"),
            "an arena no record moved in must keep its digest"
        );
        assert!(
            arena_digest(&before, "properties") != arena_digest(&after, "properties"),
            "the arena the drifted record sits in must be the one whose digest moves"
        );
    }

    #[test]
    fn each_digest_is_the_canonical_json_of_its_arena() {
        let native = two_arena_native("Box", "Length");
        let block = elided_native(&native);
        for arena in ["objects", "properties"] {
            let records = &native.namespace_any("fcstd").unwrap().arenas()[arena];
            assert_eq!(
                arena_digest(&block, arena),
                cadmpeg_core::json!(cadmpeg_ir::hash::canonical_json_sha256(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    records
                )
                .expect("the native records state canonical JSON")),
                "the digest of `{arena}` covers the bytes a CADIR document writes for it"
            );
        }
    }

    #[test]
    fn placement_snapshots_compare_calculated_frames_and_pin_other_fields() {
        for (arena, frame_field) in [
            ("attachments", "effective_frame"),
            ("product_nodes", "local_transform"),
        ] {
            let mut native = cadmpeg_ir::Native::default();
            let mut fields = serde_json::Map::new();
            fields.insert(
                "object".to_owned(),
                cadmpeg_core::json!("fcstd:native:object#Box"),
            );
            fields.insert(
                frame_field.to_owned(),
                cadmpeg_core::json!([
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]),
            );
            let record = cadmpeg_ir::NativeRecord::new(
                cadmpeg_ir::ids::Identity::new("fcstd:native:attachment#Box").unwrap(),
                fields,
            )
            .unwrap();
            native
                .namespace_any_mut(cadmpeg_ir::codec_id!("fcstd"))
                .arenas_mut()
                .insert(
                    cadmpeg_core::text::NonBlankString::new(arena).unwrap(),
                    vec![record],
                );
            let before = elided_native(&native);
            assert!(before["__arena_sha256"]["fcstd"][arena].is_null());
            assert_eq!(before["__arena_counts"]["fcstd"][arena], 1);
            assert_eq!(
                before["__arena_values"]["fcstd"][arena],
                json::to_value(&native.namespace_any("fcstd").unwrap().arenas()[arena]).unwrap()
            );
            let mut after = before.clone();
            after["__arena_values"]["fcstd"][arena][0][frame_field][0][0] =
                cadmpeg_core::json!(1.0 + cadmpeg_ir::compare::FLOAT_TOLERANCE / 4.0);
            assert!(cadmpeg_ir::compare::values_agree(&before, &after).is_ok());
            after["__arena_values"]["fcstd"][arena][0][frame_field][0][0] =
                cadmpeg_core::json!(2.0);
            assert!(cadmpeg_ir::compare::values_agree(&before, &after).is_err());
            let mut after = before.clone();
            after["__arena_values"]["fcstd"][arena][0]["object"] =
                cadmpeg_core::json!("fcstd:native:object#Other");
            assert!(cadmpeg_ir::compare::values_agree(&before, &after).is_err());
        }
    }
}

/// A geometry-depth decode agrees with the full decode outside the design
/// arenas. Every input the codec admits is cut to geometry depth.
#[test]
fn geometry_depth_agrees_with_full_depth() {
    let summary = cadmpeg_test_support::depth::assert_geometry_agrees_with_full_omitting(
        &FcstdCodec,
        &harness().fixture_inputs(),
        omit_appearances_of_shapes_left_out,
    );
    assert_eq!(summary.cut, summary.inputs - summary.refused, "{summary:?}");
}

/// A geometry decode builds no shape outside the current geometry, and so no
/// appearance of one. Removes from the full document each appearance that
/// the geometry document does not hold, that no other record of the full
/// document references, and whose object owns no body of the full
/// document's current geometry.
fn omit_appearances_of_shapes_left_out(
    full: &cadmpeg_ir::CadIr,
    geometry: &cadmpeg_ir::CadIr,
    full_outside: &mut serde_json::Value,
) {
    fn strings<'a>(
        value: &'a serde_json::Value,
        seen: &mut std::collections::HashSet<&'a str>,
        skip: &serde_json::Value,
    ) {
        if std::ptr::eq(value, skip) {
            return;
        }
        match value {
            serde_json::Value::String(s) => {
                seen.insert(s);
            }
            serde_json::Value::Array(values) => {
                for v in values {
                    strings(v, seen, skip);
                }
            }
            serde_json::Value::Object(values) => {
                for (k, v) in values {
                    seen.insert(k);
                    strings(v, seen, skip);
                }
            }
            _ => {}
        }
    }
    let held = geometry
        .model
        .appearances
        .iter()
        .map(|appearance| appearance.id.as_str())
        .collect::<BTreeSet<_>>();
    let Some(serde_json::Value::Array(appearances)) = full_outside.pointer("/model/appearances")
    else {
        return;
    };
    let mut others = std::collections::HashSet::new();
    strings(
        full_outside,
        &mut others,
        &full_outside["model"]["appearances"],
    );
    let body_objects = full
        .geometry
        .bodies
        .iter()
        .filter_map(|b| {
            b.id.as_str()
                .strip_prefix("fcstd:model:body#")?
                .split_once(':')
                .map(|(obj, _)| obj)
        })
        .collect::<std::collections::HashSet<_>>();
    let left_out = appearances
        .iter()
        .filter_map(|appearance| appearance["id"].as_str())
        .filter(|id| !held.contains(id) && !others.contains(id))
        .filter(|id| {
            let object = id
                .split_once('#')
                .and_then(|(_, key)| key.split(':').next())
                .unwrap_or_default();
            !object.is_empty() && !body_objects.contains(object)
        })
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    if let Some(serde_json::Value::Array(entries)) = full_outside.pointer_mut("/model/appearances")
    {
        entries.retain(|entry| entry["id"].as_str().is_none_or(|id| !left_out.contains(id)));
    }
}
