// SPDX-License-Identifier: Apache-2.0
//! Cross-registry decode-first conformance suite covering every registered
//! native codec in [`InputCatalog::with_builtins`].

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodePolicy, InspectOptions, LimitScope, ResourceDimension,
    ResourceLimit, ResourceLimits, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, ContentDigest, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_test_support::compound::compound_fixture;
use cadmpeg_test_support::zip_fixture::stored_archive;

use crate::{forced_input, input_names, ForcedInput, InputCatalog};

const FIXTURE_BYTE_LIMIT: usize = 768 * 1024;
const CANDIDATE_PROBE_LIMIT: usize = 8;
const HEADER_MUTATION_OFFSETS: &[usize] = &[0, 1, 4, 8, 16, 31];
const NON_CAD_EXTENSIONS: &[&str] = &[
    "expected", "golden", "json", "md", "py", "rs", "sh", "snap", "toml", "txt", "xlsx",
];

struct NamedInput {
    name: String,
    bytes: Vec<u8>,
}

struct DiscoveredFixture {
    rel_path: String,
    bytes: Vec<u8>,
}

struct CandidateFixture {
    rel_path: String,
    full_path: PathBuf,
    ext: String,
    size: u64,
    crate_dir: Option<String>,
}

struct CodecEntry<'a> {
    format_id: FormatId,
    extensions: &'static [&'static str],
    codec: &'a dyn Codec,
}

#[derive(Debug)]
struct PanicFinding {
    format: FormatId,
    operation: &'static str,
    case: String,
    message: String,
}

#[derive(Debug)]
struct ContractViolation {
    format: FormatId,
    case: String,
    detail: String,
}

#[derive(Debug)]
struct PartLeakFinding {
    format: FormatId,
    operation: &'static str,
    limit_case: &'static str,
    input_case: String,
    scope: LimitScope,
    dimension: ResourceDimension,
    label: &'static str,
    returned_ok_while_fused: bool,
}

fn native_codecs(catalog: &InputCatalog) -> Vec<CodecEntry<'_>> {
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for descriptor in catalog.descriptors() {
        let Some(codec) = descriptor.codec() else {
            continue;
        };
        let format_id = descriptor.format_id();
        assert_eq!(
            format_id,
            codec.id(),
            "descriptor format id {format_id} disagrees with codec id {}",
            codec.id()
        );
        assert!(
            seen.insert(format_id),
            "duplicate native codec registration for {format_id}"
        );
        entries.push(CodecEntry {
            format_id,
            extensions: descriptor.extensions(),
            codec,
        });
    }
    if cfg!(feature = "_codec") {
        assert!(
            !entries.is_empty(),
            "native codec features are enabled but InputCatalog registered none"
        );
    }
    entries
}

fn expected_format_ids(entries: &[CodecEntry<'_>]) -> BTreeSet<FormatId> {
    entries.iter().map(|entry| entry.format_id).collect()
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

fn run_guarded<T>(
    format: FormatId,
    operation: &'static str,
    case: &str,
    panics: &mut Vec<PanicFinding>,
    f: impl FnOnce() -> T,
) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => Some(value),
        Err(payload) => {
            panics.push(PanicFinding {
                format,
                operation,
                case: case.to_owned(),
                message: panic_message(payload.as_ref()),
            });
            None
        }
    }
}

fn assert_no_panics(suite: &str, panics: &[PanicFinding]) {
    if panics.is_empty() {
        return;
    }
    let mut report = format!("{suite}: {} panic(s) across native codecs:\n", panics.len());
    for finding in panics {
        writeln!(
            report,
            "  - {} [{} / {}]: {}",
            finding.format, finding.operation, finding.case, finding.message
        )
        .expect("writing into a String cannot fail");
    }
    panic!("{report}");
}

fn assert_no_violations(suite: &str, violations: &[ContractViolation]) {
    if violations.is_empty() {
        return;
    }
    let mut report = format!(
        "{suite}: {} contract violation(s) across native codecs:\n",
        violations.len()
    );
    for violation in violations {
        writeln!(
            report,
            "  - {} [{}]: {}",
            violation.format, violation.case, violation.detail
        )
        .expect("writing into a String cannot fail");
    }
    panic!("{report}");
}

fn deterministic_bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|index| {
            let step = u8::try_from(index % 256).expect("modulo 256 fits u8");
            step.wrapping_mul(37).wrapping_add(seed)
        })
        .collect()
}

fn iges_line(body: &str, section: char, sequence: u32) -> String {
    format!("{body:<72}{section}{sequence:>7}\n")
}

fn iges_stub() -> Vec<u8> {
    let mut out = String::new();
    out.push_str(&iges_line("Synthetic IGES stub", 'S', 1));
    out.push_str(&iges_line("1H,,1H;,4Hstub,4Hstub;", 'G', 1));
    out.push_str(&iges_line(
        "     110       1       0       0       0       0       0       000000000",
        'D',
        1,
    ));
    out.push_str(&iges_line(
        "     110       0       0       1       0                               0",
        'D',
        2,
    ));
    out.push_str(&iges_line("110,0.0,0.0,0.0,1.0,0.0,0.0;       1", 'P', 1));
    out.push_str(&iges_line("S      1G      1D      2P      1", 'T', 1));
    out.into_bytes()
}

fn universal_probes() -> Vec<NamedInput> {
    vec![
        NamedInput {
            name: "empty".to_owned(),
            bytes: Vec::new(),
        },
        NamedInput {
            name: "one_byte".to_owned(),
            bytes: vec![0x00],
        },
        NamedInput {
            name: "four_bytes".to_owned(),
            bytes: vec![0x01, 0x02, 0x03, 0x04],
        },
        NamedInput {
            name: "sixteen_bytes".to_owned(),
            bytes: deterministic_bytes(16, 13),
        },
        NamedInput {
            name: "sixty_four_bytes".to_owned(),
            bytes: deterministic_bytes(64, 91),
        },
        NamedInput {
            name: "zeros_4k".to_owned(),
            bytes: vec![0_u8; 4096],
        },
        NamedInput {
            name: "ff_4k".to_owned(),
            bytes: vec![0xff_u8; 4096],
        },
        NamedInput {
            name: "ascii_stub".to_owned(),
            bytes: b"plain ascii text stub without CAD framing\n".to_vec(),
        },
        NamedInput {
            name: "xml_stub".to_owned(),
            bytes: br#"<?xml version="1.0" encoding="UTF-8"?><root attr="1"><child/></root>"#
                .to_vec(),
        },
        NamedInput {
            name: "json_stub".to_owned(),
            bytes: br#"{"schema":"stub","items":[1,2,3],"nested":{}}"#.to_vec(),
        },
        NamedInput {
            name: "zip_stub".to_owned(),
            bytes: stored_archive(&[("entry.bin", b"stub"), ("meta.xml", b"<meta/>")]),
        },
        NamedInput {
            name: "cfb_stub".to_owned(),
            bytes: compound_fixture(),
        },
        NamedInput {
            name: "step_stub".to_owned(),
            bytes: b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n#1=CARTESIAN_POINT('',(0.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n".to_vec(),
        },
        NamedInput {
            name: "iges_stub".to_owned(),
            bytes: iges_stub(),
        },
    ]
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn has_component(path: &Path, needle: &str) -> bool {
    path.components().any(|component| match component {
        Component::Normal(name) => name.to_str() == Some(needle),
        _ => false,
    })
}

fn collect_candidates_under(
    root: &Path,
    dir: &Path,
    crate_dir: Option<&str>,
    out: &mut Vec<CandidateFixture>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort();

    let limit = u64::try_from(FIXTURE_BYTE_LIMIT).expect("fixture byte limit fits u64");
    for path in paths {
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            collect_candidates_under(root, &path, crate_dir, out);
            continue;
        }
        if !metadata.is_file() {
            continue;
        }
        let size = metadata.len();
        if size == 0 || size > limit {
            continue;
        }
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        if has_component(rel, "golden") && !has_component(rel, "fixtures") {
            continue;
        }
        let Some(ext) = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        if NON_CAD_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        out.push(CandidateFixture {
            rel_path: rel.to_string_lossy().into_owned(),
            full_path: path,
            ext,
            size,
            crate_dir: crate_dir.map(str::to_owned),
        });
    }
}

fn discover_fixture_candidates() -> Vec<CandidateFixture> {
    let root = repo_root();
    let mut candidates = Vec::new();
    let crates_dir = root.join("crates");
    if let Ok(entries) = fs::read_dir(&crates_dir) {
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let Some(name) = dir.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            let Some(suffix) = name.strip_prefix("cadmpeg-codec-") else {
                continue;
            };
            let tests_dir = dir.join("tests");
            if tests_dir.is_dir() {
                collect_candidates_under(&root, &tests_dir, Some(suffix), &mut candidates);
            }
        }
    }
    let corpus_dir = root.join("corpus");
    if corpus_dir.is_dir() {
        collect_candidates_under(&root, &corpus_dir, None, &mut candidates);
    }
    candidates
}

fn is_negative_fixture_name(rel_path: &str) -> bool {
    let file_name = Path::new(rel_path)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or(rel_path)
        .to_ascii_lowercase();
    file_name.starts_with("reject")
        || file_name.starts_with("invalid")
        || file_name.starts_with("corrupt")
        || file_name.starts_with("bad")
}

fn detect_confidence(
    entry: &CodecEntry<'_>,
    case: &str,
    bytes: &[u8],
    limits: ResourceLimits,
    panics: &mut Vec<PanicFinding>,
) -> Option<Confidence> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy { limits };
    let Ok((ctx, root)) = DecodeContext::from_root_bytes(bytes, &arena, &policy) else {
        return None;
    };
    let detected = run_guarded(entry.format_id, "detect", case, panics, || {
        entry.codec.detect(&ctx, root)
    })?;
    detected.ok()
}

fn select_fixture_for_codec(
    entry: &CodecEntry<'_>,
    candidates: &[CandidateFixture],
    panics: &mut Vec<PanicFinding>,
) -> Option<DiscoveredFixture> {
    let id = entry.format_id.as_str();
    let mut matching: Vec<&CandidateFixture> = candidates
        .iter()
        .filter(|candidate| {
            candidate.crate_dir.as_deref() == Some(id)
                || entry.extensions.contains(&candidate.ext.as_str())
        })
        .collect();
    if matching.is_empty() {
        return None;
    }
    matching.sort_by(|left, right| {
        let left_key = (
            u8::from(left.crate_dir.as_deref() != Some(id)),
            u8::from(!left.rel_path.to_ascii_lowercase().contains(id)),
            u8::from(is_negative_fixture_name(&left.rel_path)),
            left.size,
            &left.rel_path,
        );
        let right_key = (
            u8::from(right.crate_dir.as_deref() != Some(id)),
            u8::from(!right.rel_path.to_ascii_lowercase().contains(id)),
            u8::from(is_negative_fixture_name(&right.rel_path)),
            right.size,
            &right.rel_path,
        );
        left_key.cmp(&right_key)
    });

    let mut fallback = None;
    for candidate in matching.into_iter().take(CANDIDATE_PROBE_LIMIT) {
        let Ok(bytes) = fs::read(&candidate.full_path) else {
            continue;
        };
        let detected = detect_confidence(
            entry,
            &format!("fixture_pick:{}", candidate.rel_path),
            &bytes,
            ResourceLimits::service(),
            panics,
        );
        if matches!(detected, Some(confidence) if confidence > Confidence::No) {
            return Some(DiscoveredFixture {
                rel_path: candidate.rel_path.clone(),
                bytes,
            });
        }
        if fallback.is_none() {
            fallback = Some(DiscoveredFixture {
                rel_path: candidate.rel_path.clone(),
                bytes,
            });
        }
    }
    fallback
}

fn find_matching_stub<'a>(
    entry: &CodecEntry<'_>,
    probes: &'a [NamedInput],
    panics: &mut Vec<PanicFinding>,
) -> Option<&'a NamedInput> {
    probes.iter().find(|probe| {
        probe.bytes.len() >= 4
            && matches!(
                detect_confidence(
                    entry,
                    &format!("stub_pick:{}", probe.name),
                    &probe.bytes,
                    ResourceLimits::service(),
                    panics,
                ),
                Some(confidence) if confidence > Confidence::No
            )
    })
}

fn damage_variants(label: &str, bytes: &[u8]) -> Vec<NamedInput> {
    let len = bytes.len();
    let mut prefix_lengths = Vec::new();
    for candidate in [0, 1, 8, 32, len / 4, len / 2, len.saturating_sub(1)] {
        if candidate <= len && !prefix_lengths.contains(&candidate) {
            prefix_lengths.push(candidate);
        }
    }

    let mut variants = Vec::new();
    for prefix_len in prefix_lengths {
        if let Some(prefix) = bytes.get(..prefix_len) {
            variants.push(NamedInput {
                name: format!("{label}:prefix_{prefix_len}"),
                bytes: prefix.to_vec(),
            });
        }
    }
    for &offset in HEADER_MUTATION_OFFSETS {
        if offset >= len {
            continue;
        }
        let mut mutated = bytes.to_vec();
        if let Some(byte) = mutated.get_mut(offset) {
            *byte ^= 0xff;
            variants.push(NamedInput {
                name: format!("{label}:flip_byte_{offset}"),
                bytes: mutated,
            });
        }
    }
    variants
}

fn probe_guarded<T>(
    format: FormatId,
    operation: &'static str,
    case: &str,
    panics: &mut Vec<PanicFinding>,
    f: impl FnOnce() -> T,
) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(f)) {
        panics.push(PanicFinding {
            format,
            operation,
            case: case.to_owned(),
            message: panic_message(payload.as_ref()),
        });
    }
}

fn exercise_all_entry_points(
    entry: &CodecEntry<'_>,
    case: &str,
    bytes: &[u8],
    limits: ResourceLimits,
    panics: &mut Vec<PanicFinding>,
) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy { limits };
    if let Ok((ctx, root)) = DecodeContext::from_root_bytes(bytes, &arena, &policy) {
        probe_guarded(entry.format_id, "detect", case, panics, || {
            entry.codec.detect(&ctx, root)
        });
        let mut whole_cursor = Cursor::new(bytes);
        if let Ok(Some(whole)) = WholeInput::of_source(root, &mut whole_cursor) {
            probe_guarded(entry.format_id, "detect_whole", case, panics, || {
                entry.codec.detect_whole(&ctx, whole)
            });
        }
        if let Err(CodecError::ResourceLimit(limit)) = ctx.finish_session() {
            assert!(
                limit.dimension != ResourceDimension::InputBytes
                    || limit.scope == LimitScope::Session,
                "{} [{case}]: InputBytes refusal carried scope {:?}",
                entry.format_id,
                limit.scope
            );
        }
    }

    let inspect_options = InspectOptions { limits };
    probe_guarded(entry.format_id, "inspect", case, panics, || {
        entry
            .codec
            .inspect(&mut Cursor::new(bytes), &inspect_options)
    });

    let decode_options = DecodeOptions {
        policy: DecodePolicy { limits },
        ..DecodeOptions::default()
    };
    probe_guarded(entry.format_id, "decode", case, panics, || {
        entry.codec.decode(&mut Cursor::new(bytes), &decode_options)
    });
}

struct SessionCheckOutcome {
    result: Result<cadmpeg_ir::codec::DecodeResult, DecodeFailure>,
    fused: Option<ResourceLimit>,
    finished: Result<(), CodecError>,
}

fn run_decode_with_session_check(
    entry: &CodecEntry<'_>,
    case: &str,
    bytes: &[u8],
    limits: ResourceLimits,
    panics: &mut Vec<PanicFinding>,
) -> Option<SessionCheckOutcome> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy { limits };
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).ok()?;
    let result = run_guarded(entry.format_id, "decode_with_context", case, panics, || {
        entry
            .codec
            .decode_with_context(&ctx, root, &Strictness::default(), ContentDigest::Record)
    })?;
    let fused = ctx.resource_refusal();
    let finished = ctx.finish_session();
    Some(SessionCheckOutcome {
        result,
        fused,
        finished,
    })
}

fn record_part_limit_if_present(
    findings: &mut Vec<PartLeakFinding>,
    format: FormatId,
    operation: &'static str,
    limit_case: &'static str,
    input_case: &str,
    limit: ResourceLimit,
    returned_ok_while_fused: bool,
) {
    if limit.scope == LimitScope::Part || returned_ok_while_fused {
        findings.push(PartLeakFinding {
            format,
            operation,
            limit_case,
            input_case: input_case.to_owned(),
            scope: limit.scope,
            dimension: limit.dimension,
            label: limit.operation,
            returned_ok_while_fused,
        });
    }
}

fn print_part_findings(findings: &[PartLeakFinding]) {
    if findings.is_empty() {
        return;
    }
    eprintln!(
        "decode_first: {} top-level LimitScope::Part or fused-Ok observation(s):",
        findings.len()
    );
    for finding in findings {
        eprintln!(
            "  - {} [{} / {} / {}]: scope={:?} dimension={:?} op={} returned_ok_while_fused={}",
            finding.format,
            finding.operation,
            finding.limit_case,
            finding.input_case,
            finding.scope,
            finding.dimension,
            finding.label,
            finding.returned_ok_while_fused
        );
    }
}

#[test]
fn every_registered_native_codec_is_exercised() {
    let catalog = InputCatalog::with_builtins();
    let entries = native_codecs(&catalog);
    let registered = expected_format_ids(&entries);

    let mut from_input_names = BTreeSet::new();
    for name in input_names().expect("embedded registry loads") {
        let resolved = forced_input(name)
            .expect("embedded registry loads")
            .expect("input_names entry resolves");
        if let ForcedInput::Codec(native) = resolved {
            from_input_names.insert(native.id());
        }
    }
    assert_eq!(
        registered, from_input_names,
        "InputCatalog native codecs diverge from forced_input/input_names"
    );
    for id in &registered {
        let forced = forced_input(id.as_str())
            .expect("embedded registry loads")
            .expect("registered codec resolves via forced_input");
        assert!(
            matches!(forced, ForcedInput::Codec(native) if native.id() == *id),
            "{id} did not resolve to ForcedInput::Codec({id})"
        );
    }
}

#[test]
fn adversarial_and_damaged_inputs_never_panic() {
    let catalog = InputCatalog::with_builtins();
    let entries = native_codecs(&catalog);
    let expected = expected_format_ids(&entries);
    let probes = universal_probes();
    let candidates = discover_fixture_candidates();
    let limits = ResourceLimits::service();

    let mut exercised = BTreeSet::new();
    let mut panics = Vec::new();
    let mut fixture_hits = 0_usize;
    let mut stub_damage_hits = 0_usize;

    for entry in &entries {
        exercised.insert(entry.format_id);
        for probe in &probes {
            exercise_all_entry_points(entry, &probe.name, &probe.bytes, limits, &mut panics);
        }

        if let Some(fixture) = select_fixture_for_codec(entry, &candidates, &mut panics) {
            fixture_hits = fixture_hits.saturating_add(1);
            for variant in damage_variants(&fixture.rel_path, &fixture.bytes) {
                exercise_all_entry_points(
                    entry,
                    &variant.name,
                    &variant.bytes,
                    limits,
                    &mut panics,
                );
            }
        } else if let Some(stub) = find_matching_stub(entry, &probes, &mut panics) {
            stub_damage_hits = stub_damage_hits.saturating_add(1);
            for variant in damage_variants(&stub.name, &stub.bytes) {
                exercise_all_entry_points(
                    entry,
                    &variant.name,
                    &variant.bytes,
                    limits,
                    &mut panics,
                );
            }
        }
    }

    assert_eq!(exercised, expected, "not every native codec was exercised");
    eprintln!(
        "decode_first adversarial summary: codecs={} fixtures={} stub_damage={} panics={}",
        exercised.len(),
        fixture_hits,
        stub_damage_hits,
        panics.len()
    );
    assert_no_panics("adversarial_and_damaged_inputs_never_panic", &panics);
}

#[test]
fn session_fuse_and_limit_scope_contract() {
    let catalog = InputCatalog::with_builtins();
    let entries = native_codecs(&catalog);
    let expected = expected_format_ids(&entries);
    let probes = universal_probes();
    let candidates = discover_fixture_candidates();
    let fallback_non_empty = b"x".to_vec();

    let mut exercised = BTreeSet::new();
    let mut panics = Vec::new();
    let mut violations = Vec::new();
    let mut part_observations = Vec::new();

    for entry in &entries {
        exercised.insert(entry.format_id);
        let primary_fixture = select_fixture_for_codec(entry, &candidates, &mut panics);
        let primary_stub = if primary_fixture.is_none() {
            find_matching_stub(entry, &probes, &mut panics)
        } else {
            None
        };
        let (primary_name, primary_bytes): (&str, &[u8]) =
            if let Some(ref fixture) = primary_fixture {
                (&fixture.rel_path, &fixture.bytes)
            } else if let Some(stub) = primary_stub {
                (&stub.name, &stub.bytes)
            } else {
                ("fallback_1b", &fallback_non_empty)
            };

        let input_zero_limits = ResourceLimits {
            max_input_bytes: 0,
            ..ResourceLimits::service()
        };
        let decode_input_zero = DecodeOptions {
            policy: DecodePolicy {
                limits: input_zero_limits,
            },
            ..DecodeOptions::default()
        };
        if let Some(result) = run_guarded(
            entry.format_id,
            "decode",
            "max_input_bytes_0_non_empty",
            &mut panics,
            || {
                entry
                    .codec
                    .decode(&mut Cursor::new(primary_bytes), &decode_input_zero)
            },
        ) {
            match result {
                Err(DecodeFailure::Codec(CodecError::ResourceLimit(limit))) => {
                    if limit.scope != LimitScope::Session
                        || limit.dimension != ResourceDimension::InputBytes
                    {
                        violations.push(ContractViolation {
                            format: entry.format_id,
                            case: "decode/max_input_bytes_0_non_empty".to_owned(),
                            detail: format!(
                                "expected Session/InputBytes, got {:?}/{:?}",
                                limit.scope, limit.dimension
                            ),
                        });
                    }
                }
                other => {
                    violations.push(ContractViolation {
                        format: entry.format_id,
                        case: "decode/max_input_bytes_0_non_empty".to_owned(),
                        detail: format!(
                            "expected ResourceLimit(Session/InputBytes), got {}",
                            describe_decode_outcome(&other)
                        ),
                    });
                }
            }
        }

        let inspect_input_zero = InspectOptions {
            limits: input_zero_limits,
        };
        if let Some(result) = run_guarded(
            entry.format_id,
            "inspect",
            "max_input_bytes_0_non_empty",
            &mut panics,
            || {
                entry
                    .codec
                    .inspect(&mut Cursor::new(primary_bytes), &inspect_input_zero)
            },
        ) {
            match result {
                Err(CodecError::ResourceLimit(limit)) => {
                    if limit.scope != LimitScope::Session
                        || limit.dimension != ResourceDimension::InputBytes
                    {
                        violations.push(ContractViolation {
                            format: entry.format_id,
                            case: "inspect/max_input_bytes_0_non_empty".to_owned(),
                            detail: format!(
                                "expected Session/InputBytes, got {:?}/{:?}",
                                limit.scope, limit.dimension
                            ),
                        });
                    }
                }
                other => {
                    violations.push(ContractViolation {
                        format: entry.format_id,
                        case: "inspect/max_input_bytes_0_non_empty".to_owned(),
                        detail: format!(
                            "expected ResourceLimit(Session/InputBytes), got {}",
                            describe_inspect_outcome(&other)
                        ),
                    });
                }
            }
        }

        let cases = [
            ("max_input_bytes_0_empty", input_zero_limits, &[][..]),
            (
                "max_entities_0",
                ResourceLimits {
                    max_entities: 0,
                    ..ResourceLimits::service()
                },
                primary_bytes,
            ),
            (
                "max_retained_bytes_0",
                ResourceLimits {
                    max_retained_bytes: 0,
                    ..ResourceLimits::service()
                },
                primary_bytes,
            ),
        ];
        for (limit_case, limits, bytes) in cases {
            let full_case = format!("{limit_case}:{primary_name}");
            if let Some(SessionCheckOutcome {
                result,
                fused,
                finished,
            }) = run_decode_with_session_check(entry, &full_case, bytes, limits, &mut panics)
            {
                if let Some(limit) = fused {
                    if limit.scope != LimitScope::Session {
                        violations.push(ContractViolation {
                            format: entry.format_id,
                            case: full_case.clone(),
                            detail: format!(
                                "expected Session fuse, got {:?}/{:?}",
                                limit.scope, limit.dimension
                            ),
                        });
                    }
                    if result.is_ok() {
                        violations.push(ContractViolation {
                            format: entry.format_id,
                            case: full_case.clone(),
                            detail: format!(
                                "returned Ok after tripping {:?}/{:?} fuse ({})",
                                limit.scope, limit.dimension, limit.operation
                            ),
                        });
                    }
                    if !matches!(
                        finished,
                        Err(CodecError::ResourceLimit(done)) if done.scope == LimitScope::Session
                    ) {
                        violations.push(ContractViolation {
                            format: entry.format_id,
                            case: full_case.clone(),
                            detail: format!(
                                "finish_session did not return Session ResourceLimit: {finished:?}"
                            ),
                        });
                    }
                    let top_options = DecodeOptions {
                        policy: DecodePolicy { limits },
                        ..DecodeOptions::default()
                    };
                    if let Some(top_result) =
                        run_guarded(entry.format_id, "decode", &full_case, &mut panics, || {
                            entry.codec.decode(&mut Cursor::new(bytes), &top_options)
                        })
                    {
                        if !matches!(
                            top_result,
                            Err(DecodeFailure::Codec(CodecError::ResourceLimit(top)))
                                if top.scope == LimitScope::Session
                        ) {
                            violations.push(ContractViolation {
                                format: entry.format_id,
                                case: full_case.clone(),
                                detail: format!(
                                    "Codec::decode did not return Session ResourceLimit after fuse: {}",
                                    describe_decode_outcome(&top_result)
                                ),
                            });
                        }
                    }
                } else if let Err(DecodeFailure::Codec(CodecError::ResourceLimit(limit))) = result {
                    if limit.dimension == ResourceDimension::InputBytes
                        && limit.scope != LimitScope::Session
                    {
                        violations.push(ContractViolation {
                            format: entry.format_id,
                            case: full_case.clone(),
                            detail: format!("InputBytes refusal carried scope {:?}", limit.scope),
                        });
                    }
                    record_part_limit_if_present(
                        &mut part_observations,
                        entry.format_id,
                        "decode",
                        limit_case,
                        primary_name,
                        limit,
                        false,
                    );
                }
            }

            let inspect_options = InspectOptions { limits };
            if let Some(Err(CodecError::ResourceLimit(limit))) =
                run_guarded(entry.format_id, "inspect", &full_case, &mut panics, || {
                    entry
                        .codec
                        .inspect(&mut Cursor::new(bytes), &inspect_options)
                })
            {
                if limit.dimension == ResourceDimension::InputBytes
                    && limit.scope != LimitScope::Session
                {
                    violations.push(ContractViolation {
                        format: entry.format_id,
                        case: format!("inspect/{full_case}"),
                        detail: format!("InputBytes refusal carried scope {:?}", limit.scope),
                    });
                }
                record_part_limit_if_present(
                    &mut part_observations,
                    entry.format_id,
                    "inspect",
                    limit_case,
                    primary_name,
                    limit,
                    false,
                );
            }
        }
    }

    assert_eq!(exercised, expected, "not every native codec was exercised");
    print_part_findings(&part_observations);
    assert_no_panics("session_fuse_and_limit_scope_contract", &panics);
    assert_no_violations("session_fuse_and_limit_scope_contract", &violations);
}

#[test]
fn tight_part_limits_never_panic_and_report_scope() {
    let catalog = InputCatalog::with_builtins();
    let entries = native_codecs(&catalog);
    let expected = expected_format_ids(&entries);
    let probes = universal_probes();
    let candidates = discover_fixture_candidates();
    let archive_probes: Vec<&NamedInput> = probes
        .iter()
        .filter(|probe| probe.name == "zip_stub" || probe.name == "cfb_stub")
        .collect();
    let part_limits = [
        (
            "max_decompressed_bytes_per_expand_0",
            ResourceLimits {
                max_decompressed_bytes_per_expand: 0,
                ..ResourceLimits::service()
            },
        ),
        (
            "max_recursion_depth_0",
            ResourceLimits {
                max_recursion_depth: 0,
                ..ResourceLimits::service()
            },
        ),
    ];

    let mut exercised = BTreeSet::new();
    let mut panics = Vec::new();
    let mut violations = Vec::new();
    let mut part_observations = Vec::new();

    for entry in &entries {
        exercised.insert(entry.format_id);
        let mut inputs: Vec<(String, Vec<u8>)> = Vec::new();
        if let Some(fixture) = select_fixture_for_codec(entry, &candidates, &mut panics) {
            inputs.push((fixture.rel_path, fixture.bytes));
        } else if let Some(stub) = find_matching_stub(entry, &probes, &mut panics) {
            inputs.push((stub.name.clone(), stub.bytes.clone()));
        }
        for archive in &archive_probes {
            if !inputs.iter().any(|(name, _)| name == &archive.name) {
                inputs.push((archive.name.clone(), archive.bytes.clone()));
            }
        }

        for (limit_case, limits) in part_limits {
            for (input_case, bytes) in &inputs {
                let full_case = format!("{limit_case}:{input_case}");
                if let Some(SessionCheckOutcome {
                    result,
                    fused,
                    finished: _,
                }) = run_decode_with_session_check(entry, &full_case, bytes, limits, &mut panics)
                {
                    if let Some(limit) = fused {
                        if limit.scope == LimitScope::Session && result.is_ok() {
                            violations.push(ContractViolation {
                                format: entry.format_id,
                                case: full_case.clone(),
                                detail: format!(
                                    "returned Ok after tripping Session fuse {:?}",
                                    limit.dimension
                                ),
                            });
                        }
                        if limit.dimension == ResourceDimension::RecursionDepth
                            && limit.scope != LimitScope::Part
                        {
                            violations.push(ContractViolation {
                                format: entry.format_id,
                                case: full_case.clone(),
                                detail: format!(
                                    "RecursionDepth fuse carried scope {:?}",
                                    limit.scope
                                ),
                            });
                        }
                        record_part_limit_if_present(
                            &mut part_observations,
                            entry.format_id,
                            "decode_with_context",
                            limit_case,
                            input_case,
                            limit,
                            result.is_ok(),
                        );
                    } else if let Err(DecodeFailure::Codec(CodecError::ResourceLimit(limit))) =
                        result
                    {
                        if limit.dimension == ResourceDimension::RecursionDepth
                            && limit.scope != LimitScope::Part
                        {
                            violations.push(ContractViolation {
                                format: entry.format_id,
                                case: full_case.clone(),
                                detail: format!(
                                    "RecursionDepth refusal carried scope {:?}",
                                    limit.scope
                                ),
                            });
                        }
                        record_part_limit_if_present(
                            &mut part_observations,
                            entry.format_id,
                            "decode_with_context",
                            limit_case,
                            input_case,
                            limit,
                            false,
                        );
                    }
                }

                let inspect_options = InspectOptions { limits };
                if let Some(Err(CodecError::ResourceLimit(limit))) =
                    run_guarded(entry.format_id, "inspect", &full_case, &mut panics, || {
                        entry
                            .codec
                            .inspect(&mut Cursor::new(bytes), &inspect_options)
                    })
                {
                    if limit.dimension == ResourceDimension::RecursionDepth
                        && limit.scope != LimitScope::Part
                    {
                        violations.push(ContractViolation {
                            format: entry.format_id,
                            case: format!("inspect/{full_case}"),
                            detail: format!(
                                "RecursionDepth refusal carried scope {:?}",
                                limit.scope
                            ),
                        });
                    }
                    record_part_limit_if_present(
                        &mut part_observations,
                        entry.format_id,
                        "inspect",
                        limit_case,
                        input_case,
                        limit,
                        false,
                    );
                }
            }
        }
    }

    assert_eq!(exercised, expected, "not every native codec was exercised");
    let mut by_format: BTreeMap<FormatId, usize> = BTreeMap::new();
    for finding in &part_observations {
        let count = by_format.entry(finding.format).or_insert(0);
        *count = count.saturating_add(1);
    }
    eprintln!(
        "decode_first part-limit summary: codecs={} flagged_codecs={} findings={}",
        exercised.len(),
        by_format.len(),
        part_observations.len()
    );
    print_part_findings(&part_observations);
    assert_no_panics("tight_part_limits_never_panic_and_report_scope", &panics);
    assert_no_violations(
        "tight_part_limits_never_panic_and_report_scope",
        &violations,
    );
}

fn describe_decode_outcome(
    result: &Result<cadmpeg_ir::codec::DecodeResult, DecodeFailure>,
) -> &str {
    match result {
        Ok(_) => "Ok",
        Err(DecodeFailure::Codec(error)) => describe_codec_error(error),
        Err(DecodeFailure::StrictRejected { .. }) => "StrictRejected",
        Err(_) => "DecodeFailure(other)",
    }
}

fn describe_inspect_outcome(result: &Result<cadmpeg_ir::ContainerSummary, CodecError>) -> &str {
    match result {
        Ok(_) => "Ok",
        Err(error) => describe_codec_error(error),
    }
}

fn describe_codec_error(error: &CodecError) -> &str {
    match error {
        CodecError::WrongFormat(_) => "WrongFormat",
        CodecError::Malformed(_) => "Malformed",
        CodecError::InvalidInput(_) => "InvalidInput",
        CodecError::Truncated { .. } => "Truncated",
        CodecError::ResourceLimit(_) => "ResourceLimit",
        CodecError::UnsupportedDialect { .. } => "UnsupportedDialect",
        CodecError::UnsupportedTarget(_) => "UnsupportedTarget",
        CodecError::NotImplemented(_) => "NotImplemented",
        CodecError::Io(_) => "Io",
        _ => "CodecError(other)",
    }
}
