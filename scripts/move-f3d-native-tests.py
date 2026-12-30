#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Move multi-module and upper-layer tests out of F3D's native record layer.

This script performs the WP-6 test moves in `crates/cadmpeg-codec-f3d/src/`:
- `records/feature/path_features/pipe/tests.rs` -> `integration_tests/pipe_native.rs`
- `records/topology/sketch_profile/tests.rs` -> `design/decode/operands/sketch_profiles/tests.rs`
- `ids.rs::native_ids_escape_archive_names_without_losing_the_raw_stream` -> `integration_tests/native_ids.rs`
- `records/feature/scope/tests.rs::each_assumption_on_the_state_bytes_of_a_tail_is_a_loss_that_names_its_feature`
  -> `design/features/tests.rs`
- `records/feature/scope/tests.rs::a_stored_scope_renames_its_nested_identities_and_keeps_its_tokens`
  -> `integration_tests/scope_rescope.rs`
- multi-module tests in `native/tests.rs` -> `integration_tests/native_codec.rs`

It is idempotent: re-running after the moves makes no changes.

    scripts/move-f3d-native-tests.py          # apply moves in place
    scripts/move-f3d-native-tests.py --check  # exit 1 if any move is pending
"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent
KEEP_NATIVE_TESTS = {
    "null_locus_native_retained_limit_refuses_before_owned_wire_conversion",
    "native_load_refuses_orphan_history_row_with_child_and_parent",
    "canonical_asm_change_and_history_record_fast_paths_match_serde",
    "batched_native_rows_preserve_ties_and_the_original_error_ordinal",
}


def find_fn_block(text: str, name: str) -> tuple[int, int] | None:
    """Return (start, end) byte span including preceding `#[test]` attribute."""
    m = re.search(rf"(?m)^([ \t]*)(?:#\[[^\n]+\]\n[ \t]*)*fn {re.escape(name)}\b", text)
    if not m:
        return None
    start = m.start()
    brace = text.find("{", m.end())
    if brace == -1:
        raise ValueError(f"missing opening brace for fn {name}")
    depth = 0
    i = brace
    n = len(text)
    while i < n:
        c = text[i]
        if c == "/" and i + 1 < n and text[i + 1] == "/":
            nl = text.find("\n", i)
            i = n if nl == -1 else nl + 1
            continue
        if c == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                elif text[i] == '"':
                    i += 1
                    break
                else:
                    i += 1
            continue
        if c == "r" and i + 1 < n and text[i + 1] in ("#", '"'):
            j = i + 1
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                end_tok = '"' + "#" * hashes
                idx = text.find(end_tok, j + 1)
                if idx == -1:
                    raise ValueError(f"unterminated raw string in fn {name}")
                i = idx + len(end_tok)
                continue
        if c == "{":
            depth += 1
        elif c == "}":
            depth -= 1
            if depth == 0:
                end = i + 1
                if end < n and text[end] == "\n":
                    end += 1
                while end < n and text[end] == "\n":
                    end += 1
                return start, end
        i += 1
    raise ValueError(f"unterminated body for fn {name}")


def ensure_mod_decl(path: Path, decl: str, pending: list[str], check: bool) -> None:
    text = path.read_text()
    if re.search(rf"(?m)^{re.escape(decl)}$", text):
        return
    pending.append(f"add `{decl}` to {path}")
    if not check:
        updated = text.rstrip("\n") + f"\n\n{decl}\n"
        path.write_text(updated)


def ensure_cfg_test_mod_decl(path: Path, pending: list[str], check: bool) -> None:
    text = path.read_text()
    if re.search(r"(?m)^#\[cfg\(test\)\]\nmod tests;$", text):
        return
    pending.append(f"add `#[cfg(test)] mod tests;` to {path}")
    if not check:
        path.write_text(text.rstrip("\n") + "\n\n#[cfg(test)]\nmod tests;\n")


def remove_cfg_test_mod_decl(path: Path, pending: list[str], check: bool) -> None:
    text = path.read_text()
    new_text = re.sub(r"\n?#\[cfg\(test\)\]\nmod tests;\n?", "\n", text)
    if new_text != text:
        pending.append(f"remove `#[cfg(test)] mod tests;` from {path}")
        if not check:
            path.write_text(new_text.rstrip("\n") + "\n")


def run(root: Path, check: bool) -> list[str]:
    src = root / "crates/cadmpeg-codec-f3d/src"
    pending: list[str] = []
    int_mod = src / "integration_tests.rs"

    # 1. pipe/tests.rs -> integration_tests/pipe_native.rs
    pipe_old = src / "records/feature/path_features/pipe/tests.rs"
    pipe_new = src / "integration_tests/pipe_native.rs"
    if pipe_old.exists():
        if pipe_new.exists():
            raise RuntimeError(f"collision: both {pipe_old} and {pipe_new} exist")
        pending.append(f"move {pipe_old} -> {pipe_new}")
        if not check:
            body = (
                pipe_old.read_text()
                .replace(
                    "use super::PipeIndex;",
                    "use crate::records::feature::path_features::pipe::PipeIndex;",
                )
                .replace(
                    "super::super::DesignPipeConstruction",
                    "crate::records::feature::path_features::DesignPipeConstruction",
                )
                .replace(
                    "super::BODY_GUID",
                    "crate::records::feature::path_features::pipe::BODY_GUID",
                )
                .replace(
                    "super::PERSISTENT_GUID",
                    "crate::records::feature::path_features::pipe::PERSISTENT_GUID",
                )
                .replace(
                    '"design_parameter_scopes" => json::to_value(&native.design_parameter_scopes).unwrap(),',
                    '"design_parameter_scopes" => {\n            crate::native::parameter_scopes_to_json_value(&native.design_parameter_scopes).unwrap()\n        }',
                )
            )
            pipe_new.parent.mkdir(parents=True, exist_ok=True)
            pipe_new.write_text(body)
            pipe_old.unlink()
        remove_cfg_test_mod_decl(src / "records/feature/path_features/pipe.rs", pending, check)
        ensure_mod_decl(int_mod, "mod pipe_native;", pending, check)

    # 2. sketch_profile/tests.rs -> design/decode/operands/sketch_profiles/tests.rs
    sp_old = src / "records/topology/sketch_profile/tests.rs"
    sp_new = src / "design/decode/operands/sketch_profiles/tests.rs"
    if sp_old.exists():
        if sp_new.exists():
            raise RuntimeError(f"collision: both {sp_old} and {sp_new} exist")
        pending.append(f"move {sp_old} -> {sp_new}")
        if not check:
            body = (
                sp_old.read_text()
                .replace("super::DesignSketchProfileOperand", "crate::records::topology::sketch_profile::DesignSketchProfileOperand")
                .replace("super::DesignSketchProfileRegionSelection", "crate::records::topology::sketch_profile::DesignSketchProfileRegionSelection")
                .replace("operand.member_kind_assumption_loss()", "super::profile_member_kind_assumption_loss(&operand)")
            )
            sp_new.parent.mkdir(parents=True, exist_ok=True)
            sp_new.write_text(body)
            sp_old.unlink()
        remove_cfg_test_mod_decl(src / "records/topology/sketch_profile.rs", pending, check)
        ensure_cfg_test_mod_decl(src / "design/decode/operands/sketch_profiles.rs", pending, check)

    # 3. ids.rs -> integration_tests/native_ids.rs
    ids_path = src / "ids.rs"
    ids_new = src / "integration_tests/native_ids.rs"
    ids_text = ids_path.read_text()
    ids_name = "native_ids_escape_archive_names_without_losing_the_raw_stream"
    ids_span = find_fn_block(ids_text, ids_name)
    if ids_span:
        if ids_new.exists():
            raise RuntimeError(f"collision: {ids_name} still in ids.rs and {ids_new} exists")
        pending.append(f"move {ids_name} -> {ids_new}")
        if not check:
            fn_src = ids_text[ids_span[0]:ids_span[1]].strip()
            fn_src = re.sub(r"(?m)^    ", "", fn_src)
            ids_new.parent.mkdir(parents=True, exist_ok=True)
            ids_new.write_text(
                "// SPDX-License-Identifier: Apache-2.0\n\n"
                "use crate::ids::{\n"
                "    decode_identity_key_component, native_design_feature_timeline_id_in_stream,\n"
                "    native_design_type_id, native_scope, SCHEME_PREFIX,\n"
                "};\n\n"
                f"{fn_src}\n"
            )
            ids_path.write_text(ids_text[:ids_span[0]] + ids_text[ids_span[1]:])
        ensure_mod_decl(int_mod, "mod native_ids;", pending, check)

    # 4. scope/tests.rs -> design/features/tests.rs and integration_tests/scope_rescope.rs
    scope_tests = src / "records/feature/scope/tests.rs"
    scope_text = scope_tests.read_text()
    tail_name = "each_assumption_on_the_state_bytes_of_a_tail_is_a_loss_that_names_its_feature"
    tail_span = find_fn_block(scope_text, tail_name)
    if tail_span:
        feat_tests = src / "design/features/tests.rs"
        pending.append(f"move {tail_name} -> {feat_tests}")
        if not check:
            fn_src = scope_text[tail_span[0]:tail_span[1]].strip()
            fn_src = fn_src.replace(
                "use super::DesignScopeTailFlags;",
                "use crate::records::feature::scope::DesignScopeTailFlags;",
            ).replace(
                "flags.assumption_notes(",
                "super::tail_flag_assumption_notes(&flags, ",
            ).replace(
                "clear.assumption_notes(",
                "super::tail_flag_assumption_notes(&clear, ",
            )
            feat_tests.write_text(feat_tests.read_text().rstrip("\n") + f"\n\n{fn_src}\n")
            scope_text = scope_text[:tail_span[0]] + scope_text[tail_span[1]:]
            scope_tests.write_text(scope_text)

    rescope_name = "a_stored_scope_renames_its_nested_identities_and_keeps_its_tokens"
    rescope_span = find_fn_block(scope_text, rescope_name)
    rescope_new = src / "integration_tests/scope_rescope.rs"
    if rescope_span:
        if rescope_new.exists():
            raise RuntimeError(f"collision: {rescope_name} still in scope/tests.rs and {rescope_new} exists")
        pending.append(f"move {rescope_name} -> {rescope_new}")
        if not check:
            fn_src = scope_text[rescope_span[0]:rescope_span[1]].strip()
            fn_src = fn_src.replace("super::", "crate::records::feature::scope::")
            fn_src = fn_src.replace(
                "crate::bytes::test_support::reals([4.0, 3.0, 0.0])",
                "crate::test_support::reals([4.0, 3.0, 0.0])",
            ).replace(
                "let stored = json::to_value(&scope).unwrap();",
                "let stored = crate::native::parameter_scope_to_json_value(&scope).unwrap();",
            ).replace(
                "json::from_value(stored.clone()).unwrap()",
                "crate::native::parameter_scope_from_json_value(stored.clone()).unwrap()",
            ).replace(
                "json::to_value(&reread).unwrap()",
                "crate::native::parameter_scope_to_json_value(&reread).unwrap()",
            )
            fn_src = re.sub(
                r"native\s*\.set_arena\(\s*&ctx,\s*\"design_parameter_scopes\",\s*(std::slice::from_ref\(&(?:scope|plane_scope)\)),?\s*\)",
                r"crate::native::set_parameter_scopes_arena(&ctx, &mut native, \1)",
                fn_src,
            )
            rescope_new.parent.mkdir(parents=True, exist_ok=True)
            rescope_new.write_text(
                "// SPDX-License-Identifier: Apache-2.0\n\n"
                "use cadmpeg_core::serde_erase::json;\n\n"
                f"{fn_src}\n"
            )
            scope_text = scope_text[:rescope_span[0]] + scope_text[rescope_span[1]:]
            scope_tests.write_text(scope_text)
        ensure_mod_decl(int_mod, "mod scope_rescope;", pending, check)

    # 5. native/tests.rs multi-module tests -> integration_tests/native_codec.rs
    native_tests = src / "native/tests.rs"
    native_new = src / "integration_tests/native_codec.rs"
    nt_text = native_tests.read_text()
    if "decode_full_with_options" in nt_text:
        if native_new.exists():
            raise RuntimeError(f"collision: {native_tests} still has integration tests and {native_new} exists")
        pending.append(f"split multi-module tests from {native_tests} -> {native_new}")
        if not check:
            # Find every top-level `fn ` block in native/tests.rs
            fn_names = re.findall(r"(?m)^fn ([A-Za-z_][A-Za-z0-9_]*)\b", nt_text)
            kept_blocks = []
            moved_blocks = []
            for name in fn_names:
                span = find_fn_block(nt_text, name)
                if not span:
                    continue
                block = nt_text[span[0]:span[1]].rstrip()
                if name in KEEP_NATIVE_TESTS:
                    kept_blocks.append(block)
                else:
                    moved_blocks.append(block)
            header = nt_text[:nt_text.find("\n#[test]")]
            # Keep only imports needed by the 4 lower tests in native/tests.rs
            native_tests.write_text(
                "// SPDX-License-Identifier: Apache-2.0\n\n"
                "use cadmpeg_core::serde_erase::json;\n\n"
                + "\n\n".join(kept_blocks)
                + "\n"
            )
            moved_joined = "\n\n".join(moved_blocks)
            moved_joined = moved_joined.replace(
                "let catalogue_names = crate::native::F3D_FAMILIES\n        .iter()\n        .map(|row| row.arena)\n        .collect::<std::collections::BTreeSet<_>>();\n    assert_eq!(crate::native::F3D_FAMILIES.len(), 100);",
                "let family_names = crate::native::f3d_family_names();\n    let catalogue_names = family_names\n        .iter()\n        .copied()\n        .collect::<std::collections::BTreeSet<_>>();\n    assert_eq!(family_names.len(), 100);",
            ).replace(
                "fn malformed_paramesh_archive() -> Vec<u8> {",
                'const MALFORMED_PARAMESH: &str =\n    "FusionAssetName[Active]/ParaMeshGeometry.BlobParts/broken.paramesh";\n\nfn malformed_paramesh_archive() -> Vec<u8> {',
            ).replace(
                "fn deflated_protein(payload: &[u8]) -> Vec<u8> {",
                'const PROTEIN_PROPERTIES: &[u8] = b"AssetData/InstanceProperties.bin";\n\nfn deflated_protein(payload: &[u8]) -> Vec<u8> {',
            )
            native_new.parent.mkdir(parents=True, exist_ok=True)
            native_new.write_text(
                header.rstrip()
                + "\n\n"
                + moved_joined
                + "\n"
            )
        ensure_mod_decl(int_mod, "mod native_codec;", pending, check)

    return pending


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    pending = run(args.root, args.check)
    if args.check:
        if pending:
            for item in pending:
                print(item)
            return 1
        print("ok")
        return 0
    for item in pending:
        print(item)
    return 0


if __name__ == "__main__":
    sys.exit(main())
