#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for ``check-source-policy.py``."""

from __future__ import annotations

import importlib.util
import io
import json
import re
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("check-source-policy.py")
SPEC = importlib.util.spec_from_file_location("source_policy", SCRIPT)
assert SPEC and SPEC.loader
policy = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = policy
SPEC.loader.exec_module(policy)


def _pad_lines(prefix: list[str], total_lines: int, *, trailing_newline: bool = True) -> str:
    assert total_lines >= len(prefix)
    lines = prefix + [f"// filler {i}" for i in range(total_lines - len(prefix))]
    text = "\n".join(lines)
    if trailing_newline:
        return text + "\n"
    return text


class TempSourceCase(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.old_root = policy.ROOT
        policy.ROOT = self.root

    def tearDown(self) -> None:
        policy.ROOT = self.old_root
        self._tmp.cleanup()

    def write(self, relative: str, text: str) -> Path:
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def findings(self, rule: str) -> list[policy.Finding]:
        return [item for item in policy.check_source() if item.rule == rule]


class MeasurementDependencyTests(TempSourceCase):
    def test_registry_composes_document_measurement(self) -> None:
        self.write("crates/cadmpeg-registry/Cargo.toml", '[dependencies]\ncadmpeg-measure.workspace = true\n')
        self.assertEqual(self.findings("measurement_dependency"), [])

    def manifest(self, crate: str, tables: str) -> None:
        self.write(f"crates/{crate}/Cargo.toml", f'[package]\nname = "{crate}"\n\n{tables}')

    def test_codec_production_dependency_fails(self) -> None:
        self.manifest("cadmpeg-codec-step", "[dependencies]\ncadmpeg-measure.workspace = true\n")
        findings = self.findings("measurement_dependency")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-codec-step/Cargo.toml", 5)])

    def test_codec_dev_dependency_passes(self) -> None:
        self.manifest("cadmpeg-codec-step", "[dev-dependencies]\ncadmpeg-measure.workspace = true\n")
        self.assertEqual(self.findings("measurement_dependency"), [])

    def test_cli_production_dependency_passes(self) -> None:
        self.manifest("cadmpeg", "[dependencies]\ncadmpeg-measure.workspace = true\n")
        self.assertEqual(self.findings("measurement_dependency"), [])

    def test_fusion_codec_production_dependency_passes(self) -> None:
        self.manifest("cadmpeg-codec-f3d", "[dependencies]\ncadmpeg-measure.workspace = true\n")
        self.assertEqual(self.findings("measurement_dependency"), [])

    def test_fusion_codec_renamed_production_dependency_fails(self) -> None:
        self.manifest("cadmpeg-codec-f3d",
                      '[dependencies]\nmeasure = { package = "cadmpeg-measure", workspace = true }\n')
        findings = self.findings("measurement_dependency")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-codec-f3d/Cargo.toml", 5)])

    def workspace_renames_measure(self) -> None:
        self.write("Cargo.toml", '[workspace.dependencies]\n'
                   'measure = { package = "cadmpeg-measure", path = "crates/cadmpeg-measure" }\n')

    def test_workspace_renamed_codec_dependency_fails(self) -> None:
        self.workspace_renames_measure()
        self.manifest("cadmpeg-codec-step", "[dependencies]\nmeasure.workspace = true\n")
        findings = self.findings("measurement_dependency")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-codec-step/Cargo.toml", 5)])

    def test_fusion_codec_workspace_renamed_dependency_fails(self) -> None:
        self.workspace_renames_measure()
        self.manifest("cadmpeg-codec-f3d", "[dependencies]\nmeasure.workspace = true\n")
        findings = self.findings("measurement_dependency")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-codec-f3d/Cargo.toml", 5)])

    def test_test_support_production_dependency_fails(self) -> None:
        self.manifest("cadmpeg-test-support",
                      '[dependencies]\ncadmpeg-measure = { path = "../cadmpeg-measure" }\n')
        self.assertEqual(len(self.findings("measurement_dependency")), 1)

    def test_target_dependency_fails(self) -> None:
        self.manifest("cadmpeg-codec-iges",
                      "[target.'cfg(unix)'.dependencies]\ncadmpeg-measure.workspace = true\n")
        findings = self.findings("measurement_dependency")
        self.assertEqual([item.line for item in findings], [5])

    def test_renamed_dependency_fails(self) -> None:
        self.manifest("cadmpeg-codec-nx",
                      '[dependencies]\nmeasure = { package = "cadmpeg-measure", version = "0" }\n')
        self.assertEqual(len(self.findings("measurement_dependency")), 1)

    def test_fusion_writer_use_passes(self) -> None:
        self.write("crates/cadmpeg-codec-f3d/src/writer/generate/values.rs",
                   "use cadmpeg_measure::body_boxes;\n")
        self.assertEqual(self.findings("measurement_use"), [])

    def test_fusion_decoder_use_fails(self) -> None:
        self.write("crates/cadmpeg-codec-f3d/src/reader/body.rs",
                   "fn f() {}\nuse cadmpeg_measure::body_boxes;\n")
        findings = self.findings("measurement_use")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-codec-f3d/src/reader/body.rs", 2)])

    def test_codec_test_and_comment_uses_pass(self) -> None:
        self.write("crates/cadmpeg-codec-step/src/reader.rs",
                   "// cadmpeg_measure reads the output.\n"
                   "#[cfg(test)]\nmod tests {\n    use cadmpeg_measure::body_boxes;\n}\n")
        self.write("crates/cadmpeg-codec-f3d/src/integration_tests/boxes.rs",
                   "use cadmpeg_measure::body_boxes;\n")
        self.assertEqual(self.findings("measurement_use"), [])


class CodecDependencyTests(TempSourceCase):
    def manifest(self, crate: str, tables: str) -> None:
        self.write(f"crates/{crate}/Cargo.toml", f'[package]\nname = "{crate}"\n\n{tables}')

    def test_unlisted_production_edge_fails(self) -> None:
        self.manifest("cadmpeg-codec-creo", "[dependencies]\ncadmpeg-codec-iges.workspace = true\n")
        findings = self.findings("codec_dependency")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-codec-creo/Cargo.toml", 5)])

    def test_ironcad_sldprt_edge_fails(self) -> None:
        self.manifest("cadmpeg-codec-ironcad",
                      "[dependencies]\ncadmpeg-codec-sldprt.workspace = true\n")
        findings = self.findings("codec_dependency")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-codec-ironcad/Cargo.toml", 5)])

    def test_dev_dependency_passes(self) -> None:
        self.manifest("cadmpeg-codec-f3d", "[dev-dependencies]\ncadmpeg-codec-step.workspace = true\n")
        self.assertEqual(self.findings("codec_dependency"), [])

    def test_target_table_edge_fails(self) -> None:
        self.manifest("cadmpeg-codec-iges",
                      "[target.'cfg(unix)'.dependencies]\ncadmpeg-codec-step.workspace = true\n")
        self.assertEqual([item.line for item in self.findings("codec_dependency")], [5])

    def test_renamed_edge_fails(self) -> None:
        self.manifest("cadmpeg-codec-nx",
                      '[dependencies]\nstep = { package = "cadmpeg-codec-step", version = "0" }\n')
        findings = self.findings("codec_dependency")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-codec-nx/Cargo.toml", 5)])

    def test_stale_allowance_fails(self) -> None:
        self.manifest("cadmpeg-codec-ironcad", "[dependencies]\ncadmpeg-ir.workspace = true\n")
        allowance = {("cadmpeg-codec-ironcad", "cadmpeg-codec-sldprt")}
        with patch.object(policy, "CODEC_DEPENDENCY_ALLOWLIST", allowance):
            findings = self.findings("codec_dependency")
        self.assertEqual([item.message[:6] for item in findings], ["Stale "])

    def test_codec_family_allows_facade_to_helper_only(self) -> None:
        self.write(
            "Cargo.toml",
            '[workspace.dependencies]\n'
            'native = { package = "cadmpeg-f3d-native", path = "crates/cadmpeg-f3d-native" }\n',
        )
        self.manifest("cadmpeg-codec-f3d", "[dependencies]\nnative.workspace = true\n")
        self.manifest("cadmpeg-f3d-native", "[dependencies]\ncadmpeg-ir.workspace = true\n")
        self.manifest("cadmpeg-f3d-extra", "[dependencies]\ncadmpeg-ir.workspace = true\n")
        self.manifest("cadmpeg-sldprt-helper", "[dependencies]\ncadmpeg-ir.workspace = true\n")
        families = {
            "f3d": ("cadmpeg-codec-f3d", "cadmpeg-f3d-native", "cadmpeg-f3d-extra"),
            "sldprt": ("cadmpeg-codec-sldprt", "cadmpeg-sldprt-helper"),
        }
        with patch.dict(policy._CODEC_FAMILIES.CODEC_FAMILIES, families, clear=True):
            self.assertEqual(self.findings("codec_dependency"), [])

            self.manifest("cadmpeg-f3d-native", "[dependencies]\ncadmpeg-codec-f3d.workspace = true\n")
            reverse = self.findings("codec_dependency")
            self.assertEqual([(item.path, item.line) for item in reverse],
                             [("crates/cadmpeg-f3d-native/Cargo.toml", 5)])
            self.assertIn("helper crate", reverse[0].message)

            self.manifest("cadmpeg-f3d-native", "[dependencies]\ncadmpeg-f3d-extra.workspace = true\n")
            self.assertEqual(len(self.findings("codec_dependency")), 1)

            self.manifest("cadmpeg-f3d-native", "[dependencies]\ncadmpeg-codec-step.workspace = true\n")
            self.assertEqual(len(self.findings("codec_dependency")), 1)

            self.manifest("cadmpeg-codec-step", "[dependencies]\ncadmpeg-f3d-native.workspace = true\n")
            step_findings = [item for item in self.findings("codec_dependency")
                             if item.path == "crates/cadmpeg-codec-step/Cargo.toml"]
            self.assertEqual(len(step_findings), 1)
            self.manifest("cadmpeg-codec-step", "[dependencies]\ncadmpeg-ir.workspace = true\n")

            self.manifest("cadmpeg-f3d-native", "[dependencies]\ncadmpeg-sldprt-helper.workspace = true\n")
            self.assertEqual(len(self.findings("codec_dependency")), 1)

    def test_codec_family_helper_patterns_measure_and_native_bytes(self) -> None:
        helper_src = self.write(
            "crates/cadmpeg-f3d-native/src/native.rs",
            "use cadmpeg_measure::body_boxes;\n"
            "#[derive(Serialize)]\n"
            "struct Wire { bytes: Vec<u8> }\n",
        )
        self.manifest("cadmpeg-f3d-native", "[dependencies]\ncadmpeg-measure.workspace = true\n")
        families = {"f3d": ("cadmpeg-codec-f3d", "cadmpeg-f3d-native")}
        with patch.dict(policy._CODEC_FAMILIES.CODEC_FAMILIES, families, clear=True):
            self.assertEqual(len(self.findings("measurement_dependency")), 1)
            self.assertEqual(len(self.findings("measurement_use")), 1)
            self.assertEqual(len(self.findings("native_byte_array")), 1)
            seen_targets: list[list[str]] = []

            def fake_rg(targets: list[str], pattern: str, *, multiline: bool = False) -> set[Path]:
                seen_targets.append(list(targets))
                return {helper_src.resolve()}

            with patch.object(policy, "_rg_matching_files", side_effect=fake_rg):
                candidates = policy._native_byte_candidates()
            self.assertEqual(candidates, {helper_src.resolve()})
            self.assertTrue(any("crates/cadmpeg-f3d-native" in t for t in seen_targets))
            self.assertEqual(policy._codec_format("cadmpeg-f3d-native"), "f3d")


class ModuleLayersTests(TempSourceCase):
    def crate(self, layers: str = "", **modules: str) -> list[policy.Finding]:
        root = "".join(f"mod {name};\n" for name in modules)
        self.write("crates/cadmpeg-ir/src/lib.rs", modules.pop("lib", "") + root)
        for name, text in modules.items():
            self.write(f"crates/cadmpeg-ir/src/{name}.rs", text)
        if layers:
            self.write("docs/module-layers.toml", layers)
        return self.findings("module_layers")

    def test_one_direction_passes(self) -> None:
        self.assertEqual(self.crate(low="pub(crate) fn f() {}\n", high="use crate::low::f;\n"), [])

    def test_a_cycle_fails_at_the_smaller_side(self) -> None:
        found = self.crate(low="use crate::high::g;\n", high="use crate::low::{a, b};\nfn h() { crate::low::a() }\n")
        self.assertEqual([(item.path, item.line) for item in found], [("crates/cadmpeg-ir/src/low.rs", 1)])
        self.assertIn("high -> low -> high", found[0].message)

    def test_each_spelling_of_a_reference_counts(self) -> None:
        for text in ("use super::high::g;\n", "fn f() { crate::high::g() }\n", "use cadmpeg_ir::high::g;\n",
                     "use crate::{high::g};\n", "use crate::G;\n", "macro_rules! m { () => { $crate::high::g() } }\n"):
            with self.subTest(text):
                found = self.crate(lib="pub use high::G;\n", low=text, high="use crate::low::f;\n")
                self.assertEqual(len(found), 1)

    def test_comments_strings_and_tests_do_not_count(self) -> None:
        low = '// crate::high::g\nconst S: &str = "crate::high::g";\n#[cfg(test)]\nmod tests { use crate::high::g; }\n'
        self.assertEqual(self.crate(low=low, high="use crate::low::f;\n"), [])

    def test_a_longer_cycle_fails(self) -> None:
        found = self.crate(a="use crate::b::x;\n", b="use crate::c::x;\n", c="use crate::a::x;\n")
        self.assertIn("a -> b -> c -> a", found[0].message)

    def test_a_listed_reference_passes_until_it_is_not_needed(self) -> None:
        layers = '[cadmpeg-ir.backward]\nlow = ["high"]\n'
        self.assertEqual(self.crate(layers, low="use crate::high::g;\n", high="use crate::low::f;\n"), [])
        gone = self.crate(layers, low="\n", high="use crate::low::f;\n")
        self.assertEqual([item.path for item in gone], ["docs/module-layers.toml"])
        one_way = self.crate(layers, low="use crate::high::g;\n", high="\n")
        self.assertIn("no longer closes a cycle", one_way[0].message)

    def test_the_stated_order_rejects_an_upward_reference_without_a_cycle(self) -> None:
        layers = '[cadmpeg-ir]\norder = [["low"], ["high"]]\n'
        found = self.crate(layers, low="use crate::high::g;\n", high="\n")
        self.assertEqual([(item.path, item.line) for item in found], [("crates/cadmpeg-ir/src/low.rs", 1)])
        self.assertEqual(self.crate(layers, low="\n", high="use crate::low::f;\n"), [])

    def test_a_table_for_a_missing_crate_or_module_fails(self) -> None:
        self.assertEqual(len(self.crate('[cadmpeg-gone]\norder = []\n', low="\n")), 1)
        self.assertEqual(len(self.crate('[cadmpeg-ir]\norder = [["gone"]]\n', low="\n")), 1)


class ForeignNativeNamespaceTests(TempSourceCase):
    src = "crates/cadmpeg-codec-step/src"

    def lines(self, source: str, name: str = "lib.rs", src: str = src) -> list[int]:
        self.write(f"{src}/{name}", source)
        return [item.line for item in self.findings("foreign_native_namespace")]

    def test_token_access_passes(self) -> None:
        self.assertEqual(self.lines('''
fn f() {
    ir.native.own(token);
    ir.native.own_mut(token);
    dispositions.namespace("step", NativeDisposition::Written);
}
'''), [])

    def test_any_namespace_accessors_fail_in_every_spelling(self) -> None:
        for use in ('ir.native.namespace_any("iges")', 'ir . native\n. namespace_any_mut (id)',
                    'ir.native.iter_any()', 'Native::iter_any(&ir.native)',
                    '<cadmpeg_ir::Native>::namespace_any(&ir.native, "iges")',
                    'natives.map(Native::iter_any)', 'ir.native.r#iter_any()'):
            with self.subTest(use=use):
                self.assertEqual(len(self.lines(f"fn f() {{ {use}; }}\n", "writer.rs")), 1)

    def test_any_namespace_accessors_pass_outside_production_codec_code(self) -> None:
        use = 'fn f() { ir.native.namespace_any("iges"); Native::iter_any(&ir.native); }\n'
        for name in ("writer/tests.rs", "integration_tests/round_trip.rs", "../examples/demo.rs",
                     "../../cadmpeg/src/query.rs", "../../cadmpeg-ir/src/native.rs"):
            self.write(f"{self.src}/{name}", use)
        self.assertEqual(self.lines(f'''
// ir.native.iter_any()
const EXAMPLE: &str = "ir.native.iter_any()";
#[cfg(test)]
mod tests {{ {use} }}
''', "writer.rs"), [])

    def backend(self, value: str, trait: str = "CodecBackend") -> str:
        return f"impl {trait} for Codec {{\n    const FORMAT: FormatId = {value};\n}}\n"

    def test_own_backend_format_passes(self) -> None:
        for value in ("cadmpeg_ir::format_id!(FORMAT)",
                      "cadmpeg_ir::format_id!(dialect::FORMAT)",
                      "cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT)",
                      "::cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT)",
                      "cadmpeg_ir::format_id!{FORMAT}", "cadmpeg_ir::format_id![FORMAT]",
                      "cadmpeg_ir::format_id!(\n        dialect::registry_ids::FORMAT\n    )",
                      "<Self as CodecBackend>::FORMAT",
                      "<Self as ::cadmpeg_ir::codec::CodecBackend>::FORMAT"):
            for trait in ("CodecBackend", "EncoderBackend"):
                with self.subTest(value=value, trait=trait):
                    self.assertEqual(self.lines(self.backend(value, trait)), [])

    def test_foreign_backend_format_fails(self) -> None:
        for value in ('cadmpeg_ir::format_id!("iges")', 'cadmpeg_ir::format_id!("step")',
                      "cadmpeg_ir::format_id!(cadmpeg_asm::dialect::registry_ids::FORMAT)",
                      "cadmpeg_ir::format_id!(FORMAT]", "format_id!(FORMAT)", "FOREIGN",
                      "<IgesCodec as CodecBackend>::FORMAT", "<Self as Other>::FORMAT"):
            for trait in ("CodecBackend", "EncoderBackend"):
                with self.subTest(value=value, trait=trait):
                    self.assertEqual(self.lines(self.backend(value, trait)), [2])

    def test_each_backend_format_is_checked(self) -> None:
        own = self.backend("cadmpeg_ir::format_id!(FORMAT)")
        self.assertEqual(self.lines(own + self.backend("FOREIGN", "EncoderBackend")), [5])

    def test_registry_format_text_passes(self) -> None:
        self.assertEqual(self.lines('pub(crate) const FORMAT: &str = "step";\n',
                                    "dialect/registry_ids.rs"), [])

    def test_solidcraft_codec_format_is_scoped_to_its_crate(self) -> None:
        source = self.backend("<SolidcraftCodec as CodecBackend>::FORMAT", "EncoderBackend")
        self.assertEqual(self.lines(source, src="crates/cadmpeg-codec-solidcraft/src"), [])
        self.assertEqual(self.lines(source), [2])

    def test_backend_format_in_tests_passes(self) -> None:
        source = self.backend('cadmpeg_ir::format_id!("cadir")')
        self.assertEqual(self.lines(f"#[cfg(test)]\nmod tests {{\n{source}}}\n"), [])

    def test_format_modules_keep_their_files(self) -> None:
        self.assertEqual(self.lines('''
mod dialect;
#[path = "other.rs"]
mod other;
#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
'''), [])
        for source in ('#[path = "dialect_test.rs"] mod dialect;',
                       '#[path = "dialect/registry_ids.rs"] mod dialect;',
                       '#[allow(dead_code)] #[path = r"dialect_test.rs"] pub mod r#dialect;',
                       '#[cfg_attr(all(), path = "dialect_test.rs")] mod dialect;',
                       '#[path = "registry_ids_test.rs"] pub(crate) mod registry_ids;',
                       '#[path = "dialect_test.rs"] #[doc = "text"] mod dialect;'):
            with self.subTest(source=source):
                self.assertEqual(self.lines(source + "\n"), [1])


class ForeignCodecSemanticsTests(TempSourceCase):
    src = "crates/cadmpeg-codec-solidcraft/src"

    def test_named_expression_dialects_belong_to_their_writers(self) -> None:
        for codec, variants in (
            ("f3d", ["Fusion", "FusionCam"]), ("freecad", ["FreeCad"]),
            ("sldprt", ["SolidWorks"]), ("inventor", ["Inventor"]),
            ("catia", ["Catia"]), ("nx", ["Nx"]), ("creo", ["Creo"]),
        ):
            source = "".join(f"consume(ExpressionDialect :: {v});\n" for v in variants)
            self.write(f"crates/cadmpeg-codec-{codec}/src/writer.rs", source)
            self.write(f"{self.src}/writer/nested/expr.rs", source)
            with self.subTest(codec=codec):
                findings = self.findings("foreign_codec_semantics")
                self.assertEqual([(f.path, f.line) for f in findings],
                                 [(f"{self.src}/writer/nested/expr.rs", i + 1)
                                  for i in range(len(variants))])

    def test_native_kind_dispatch(self) -> None:
        self.write(f"{self.src}/writer.rs", '''fn write() {
    if kind.as_str() == /* name */ "f3d:coincident" {}
    if r##"sldprt:angle"## != key {}
    match key {
        "fcstd:Mode" |
        "iges:curve" if enabled => emit(),
        _ => skip(),
    }
    matches!(kind.as_str(), "f3d:Canvas" | "solidcraft:other");
    if key == cadmpeg_ir::codec_name!("nx:Flip") {}
    if id.starts_with("f3d:") {}
    if let Some(x) = id.strip_prefix("inventor:") {}
}''')
        self.assertEqual([f.line for f in self.findings("foreign_codec_semantics")],
                         [2, 3, 5, 6, 9, 10, 11, 12])

    def test_source_format_dispatch(self) -> None:
        self.write(f"{self.src}/writer/mod.rs", '''fn write() {
    if source.format == cadmpeg_ir::codec_id!("f3d") {}
    if ir.source . format.as_str() !=
        /* foreign */ r#"fcstd"# {}
    if codec_id!("sldprt") == ir.source.format {}
    if source.format.as_str().eq_ignore_ascii_case("step") {}
    match ir.source.format.as_str() {
        "f3d" | "fcstd" => synthesize(),
        "solidcraft" => replay(),
        _ => report("iges"),
    }
    matches!(source.format, codec_id!("nx"));
    ir.source.as_ref().filter(|source| source.format() == "f3d");
    match source.format() { "step" => step(), _ => skip() }
    if source.format.eq(&codec_id!("iges")) {}
}''')
        self.assertEqual([f.line for f in self.findings("foreign_codec_semantics")],
                         [2, 4, 5, 6, 8, 8, 12, 13, 14, 15])

    def test_grouped_imports_and_nested_patterns(self) -> None:
        self.write(f"{self.src}/writer.rs", '''use cadmpeg_ir::design::expr::ExpressionDialect::{
    Fusion as Other, Native,
    FreeCad,
};
fn write() {
    match pair { ("f3d:Canvas", _) => emit(), _ => skip() }
    if matches!(key, Some("fcstd:Mode")) {}
    if let Some("sldprt:draft") = kind {}
    if let "f3d" = ir.source.format.as_str() {}
}''')
        self.assertEqual([f.line for f in self.findings("foreign_codec_semantics")],
                         [2, 3, 6, 7, 8, 9])

    def test_own_format_and_opaque_metadata_pass(self) -> None:
        self.write("crates/cadmpeg-codec-freecad/src/writer.rs", '''fn write() {
    if source.format == cadmpeg_ir::codec_id!("fcstd") { patch(); }
    if source.format() == "fcstd" { patch(); }
    if key.as_str() == "fcstd:Mode" { replay(); }
    match source.format.as_str() { "fcstd" => own(), _ => generic() }
    match source.format() { key if log(key, "f3d:Canvas") => own(), _ => generic() }
    report(source.format, "f3d:Canvas", "f3d");
    if matches!(source.format, key if log(key, "nx")) {}
    if matches!("f3d:Canvas", _name) {}
    let name = match label { "step" => "f3d:Canvas", _ => "nx" };
    let enabled = label == "step" || matches!(label, "nx" | "f3d");
    if key == "custom:foo" || key == "f3d_extra:foo" {}
    if source.format != target { report(key); }
    consume(ExpressionDialect::Native(name), ExpressionDialect::Spreadsheet);
}''')
        self.assertEqual(self.findings("foreign_codec_semantics"), [])

    def test_masks_literals_comments_and_tests_and_skips_non_writers(self) -> None:
        violation = 'fn f() { if x == "f3d:Canvas" { emit(ExpressionDialect::Fusion); } }\n'
        self.write(f"{self.src}/writer.rs", f'''
// {violation}
/* {violation} */
const EXAMPLE: &str = r#"{violation}"#;
#[test] {violation}
#[cfg(test)] mod tests {{ {violation} }}
''')
        for name in ("reader.rs", "writer/tests.rs", "writer/tests/expr.rs",
                     "integration_tests/encode.rs", "writer_helpers.rs"):
            self.write(f"{self.src}/{name}", violation)
        self.write("crates/cadmpeg-ir/src/writer.rs", violation)
        self.assertEqual(self.findings("foreign_codec_semantics"), [])


class AnalysisCacheTests(unittest.TestCase):
    def test_session_reuses_analysis_and_releases_it(self):
        source = 'fn f() { /* comment */ }'
        @policy.analysis_session
        def analyze():
            first = policy.production_source(source)
            self.assertIs(first, policy.production_source(source))
            return first
        first = analyze()
        self.assertEqual(first, analyze())
        self.assertIsNot(first, analyze())
        self.assertIsNone(policy._ANALYSIS.get())

    def test_session_releases_analysis_after_failure(self):
        @policy.analysis_session
        def analyze():
            policy.production_source('fn f() {}')
            raise ValueError('failure')
        with self.assertRaises(ValueError):
            analyze()
        self.assertIsNone(policy._ANALYSIS.get())


class StripCfgTest(unittest.TestCase):
    def test_long_flat_cfg_does_not_backtrack(self) -> None:
        # A subprocess deadline also bounds failures if the old regex returns.
        probe = """
import runpy, sys
classify = runpy.run_path(sys.argv[1])["attr_is_test_cfg"]
prefix = "#[cfg(all(" + " ," * 10000
assert not classify(prefix + "))]")
assert classify(prefix + "test))]")
assert not classify('#[cfg(all(any(test, feature = "x")))]')
"""
        subprocess.run(
            [sys.executable, "-c", probe, str(SCRIPT)],
            check=True, timeout=5, capture_output=True, text=True,
        )

    def test_strips_cfg_test_mod_body(self) -> None:
        text = (
            "fn prod() { from_le_bytes(); }\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn t() { from_le_bytes(); }\n"
            "}\n"
            "fn other() { from_be_bytes(); }\n"
        )
        stripped, _ = policy.production_source(text)
        self.assertEqual(
            policy.FROM_ENDIAN.findall(stripped),
            ["from_le_bytes", "from_be_bytes"],
        )

    def test_strips_cfg_test_fn_whose_signature_holds_an_array_type(self) -> None:
        text = (
            "fn prod() { from_le_bytes(); }\n"
            "#[cfg(test)]\n"
            "fn helper(sizes: Option<[f64; 3]>) -> u8 {\n"
            "    from_be_bytes();\n"
            "    0\n"
            "}\n"
            "fn other() { from_le_bytes(); }\n"
        )
        stripped, _ = policy.production_source(text)
        self.assertEqual(
            policy.FROM_ENDIAN.findall(stripped),
            ["from_le_bytes", "from_le_bytes"],
        )

    def test_same_line_item_boundaries_preserve_locations_and_line_counts(self) -> None:
        text = '#[test] fn fixture() {} fn production() { from_le_bytes(); }\n'
        code, count = policy.production_source(text)
        self.assertEqual(len(code), len(text))
        self.assertEqual(count, 1)
        self.assertNotIn("fixture", code)
        self.assertEqual(code.index("from_le_bytes"), text.index("from_le_bytes"))
        self.assertEqual(policy.production_source('#[test] fn fixture() {}\n')[1], 0)

    def test_incomplete_test_item_is_retained_conservatively(self) -> None:
        text = '#[test] fn fixture() { from_le_bytes();\n'
        code, count = policy.production_source(text)
        self.assertIn("from_le_bytes", code)
        self.assertEqual(count, 1)

    def test_keeps_non_test_cfg(self) -> None:
        text = "#[cfg(feature = \"x\")]\nfn f() { from_le_bytes(); }\n"
        stripped, _ = policy.production_source(text)
        self.assertEqual(policy.FROM_ENDIAN.findall(stripped), ["from_le_bytes"])

    def test_masks_cfg_test_items_and_counts_only_production_lines(self) -> None:
        text = (
            "fn prod() {}\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn t() {}\n"
            "}\n"
            "fn other() {}\n"
        )
        code, count = policy.production_source(text)
        self.assertEqual(count, 2)
        self.assertEqual(len(code), len(text))
        self.assertEqual(code.splitlines()[0], "fn prod() {}")
        self.assertEqual(code.splitlines()[5], "fn other() {}")
        self.assertTrue(all(not line.strip() for line in code.splitlines()[1:5]))

    def test_cfg_classification_keeps_production_and_masks_test_only_items(self) -> None:
        for expression, test_only in [
            ("test", True), ('all(test, feature = "schema")', True),
            ('all(feature = "schema", test)', True),
            ("not(test)", False), ('any(feature = "examples", test)', False),
            ('feature = "test"', False), ("not(not(test))", False),
        ]:
            with self.subTest(expression=expression):
                source = f"#[cfg({expression})]\nfn f() {{ from_le_bytes(); }}\n"
                code, count = policy.production_source(source)
                self.assertEqual(count, 0 if test_only else 2)
                self.assertEqual("from_le_bytes" in code, not test_only)
                self.assertEqual(policy.attr_is_test_cfg(f"#[cfg({expression})]"), test_only)

    def test_multiline_attributes_and_literal_braces_preserve_locations(self) -> None:
        source = (
            "#[cfg(\n test\n)]\n#[allow(dead_code)]\n"
            'fn test_only() { let s = "}"; }\n'
            'fn prod() { let s = "#[cfg(test)]"; }\n'
            "fn other() { from_le_bytes(); }"
        )
        code, count = policy.production_source(source)
        self.assertEqual(count, 2)
        self.assertEqual(len(code), len(source))
        findings = policy.scan_patterns(policy.ROOT / "source.rs", source)
        self.assertEqual([(f.rule, f.line) for f in findings], [("unapproved_endian_read", 7)])


class PatternFilters(unittest.TestCase):
    def test_lifetimes_and_loop_labels_do_not_hide_code(self) -> None:
        text = "'outer: loop { from_le_bytes(); break 'outer; }\n"
        self.assertEqual(policy.mask_rust_non_code(text), text)

    def test_nested_comments_are_one_non_code_span(self) -> None:
        text = '/* outer /* inner */ from_le_bytes(); */ from_be_bytes();'
        self.assertEqual(
            policy.FROM_ENDIAN.findall(policy.mask_rust_non_code(text)),
            ["from_be_bytes"],
        )

    def test_raw_string_backslash_does_not_escape_its_end(self) -> None:
        text = 'let s = r"backslash\\"; from_le_bytes();'
        self.assertEqual(
            policy.FROM_ENDIAN.findall(policy.mask_rust_non_code(text)),
            ["from_le_bytes"],
        )

    def test_literals_keep_positions_and_do_not_consume_following_code(self) -> None:
        for literal in [
            "'a'", "'é'", r"'\u{1f600}'", r"'\x41'", r"'\''", "b'a'",
            '"from_le_bytes()\\\""', 'r##"from_le_bytes() \\"#"##',
            'br"from_le_bytes()\\"', 'cr#"from_le_bytes()"#',
        ]:
            with self.subTest(literal=literal):
                text = literal + ';\nfrom_be_bytes();'
                masked = policy.mask_rust_non_code(text)
                self.assertEqual(len(masked), len(text))
                self.assertEqual(masked.count('\n'), text.count('\n'))
                self.assertEqual(policy.FROM_ENDIAN.findall(masked), ["from_be_bytes"])

    def test_test_support_is_not_production_source(self) -> None:
        self.assertFalse(
            policy.is_production_rs(
                Path("crates/codec/src/test_support/fixture_builder.rs")
            )
        )

    def test_integer_clamp_reports_every_form(self) -> None:
        source = (
            "fn production() {\n"
            "    value.unwrap_or(u8::MAX);\n"
            "    value.unwrap_or( i16::MIN );\n"
            "    value.unwrap_or_else(|_| usize::MAX);\n"
            "    value.unwrap_or_else( |_| u128::MIN );\n"
            "    value.unwrap_or_else(|| u64::MAX);\n"
            "}\n"
        )
        findings = policy.scan_patterns(policy.ROOT / "source.rs", source)
        self.assertEqual(
            [(finding.rule, finding.line) for finding in findings],
            [("integer_clamp", line) for line in range(2, 7)],
        )

    def test_integer_clamp_ignores_tests_and_comments(self) -> None:
        source = (
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn test() { value.unwrap_or(u64::MAX); }\n"
            "}\n"
            "// value.unwrap_or_else(|_| i64::MIN);\n"
        )
        findings = policy.scan_patterns(policy.ROOT / "source.rs", source)
        self.assertEqual([finding for finding in findings if finding.rule == "integer_clamp"], [])

    def test_production_filter_rejects_test_paths(self) -> None:
        self.assertFalse(policy.is_production_rs(Path("crates/c/src/foo_test.rs")))
        self.assertFalse(policy.is_production_rs(Path("crates/c/tests/foo.rs")))
        self.assertFalse(policy.is_production_rs(Path("crates/c/src/tests.rs")))
        self.assertTrue(policy.is_production_rs(Path("crates/c/src/decode.rs")))

    def test_bare_tolerance_includes_seven_eight_eleven(self) -> None:
        text = (
            "a 1e-6 b 1e-7 c 1e-8 d 1e-9 e 1e-10 f 1e-11 g 1e-12 "
            "h 1e-18 i 1.0e-9 j 1.00E-10\n"
        )
        self.assertEqual(
            policy.BARE_TOLERANCE.findall(text),
            [
                "1e-6",
                "1e-7",
                "1e-8",
                "1e-9",
                "1e-10",
                "1e-11",
                "1e-12",
                "1.0e-9",
                "1.00E-10",
            ],
        )

    def test_source_masks_comments_and_literals(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "source.rs"
            path.write_text(
                '// from_le_bytes 1e-9\nconst NOTE: &str = "from_be_bytes 1e-8";\n'
                "fn actual() { from_le_bytes(); let _ = 1e-7; }\n",
                encoding="utf-8",
            )
            source, _ = policy.production_source(path.read_text())
        self.assertEqual(policy.FROM_ENDIAN.findall(source), ["from_le_bytes"])
        self.assertEqual(len([item for item in policy.scan_patterns(policy.ROOT / "source.rs", source) if item.rule == "bare_tolerance"]), 1)

    def test_bare_tolerance_excludes_named_threshold_initializers(self) -> None:
        text = (
            "const EPS_DIRECT: f64 = 1e-9;\n"
            "pub(crate) static EPS_STATIC: f64 = 1.0e-10;\n"
            "let direct = 1e-9;\n"
            "let formatted = 1.0e-10;\n"
            "const DERIVED: f64 = f64::from_bits(1e-9 as u64);\n"
            "const MULTILINE: f64 =\n"
            "    1.0e-11;\n"
        )
        self.assertEqual(len([item for item in policy.scan_patterns(policy.ROOT / "source.rs", text) if item.rule == "bare_tolerance"]), 3)

    def test_vec_repeat_scanner_ignores_nested_delimiters_and_strings(self) -> None:
        text = r'''
            let bytes = vec![0u8; len];
            let nested = vec![[0; 2]; outer_len];
            let message = vec![format!("a; b")];
            // vec![0; commented_len]
        '''
        self.assertEqual(
            [count for _, count in policy.iter_vec_repeats(policy.mask_rust_non_code(text))],
            ["len", "outer_len"],
        )

    def test_vec_patterns_use_masked_source_and_report_nested_repeats(self) -> None:
        source = '\n'.join([
            'let text = r#"vec![0; hidden]; ]"#;',
            "let nested = vec![vec![0; inner]; outer];",
            'let quoted = vec!["]; /*"; count];',
            "/* vec![0; hidden] */ let safe = vec![0; 4];",
        ])
        hits = policy.scan_patterns(policy.ROOT / "source.rs", source)
        self.assertEqual([(f.rule, f.line) for f in hits], [
            ("unchecked_vec_repeat", 2), ("unchecked_vec_repeat", 2),
            ("unchecked_vec_repeat", 3),
        ])

    def test_existing_collection_lengths_are_accepted_repeat_sizes(self) -> None:
        self.assertIsNotNone(policy.EXISTING_LEN_REPEAT.fullmatch("records.len()"))
        self.assertIsNotNone(
            policy.EXISTING_LEN_REPEAT.fullmatch("self.records.len() + 1")
        )
        self.assertIsNone(policy.EXISTING_LEN_REPEAT.fullmatch("parsed_count"))

    def test_from_endian_counts_non_codec_crates(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for relative, source in (
                (
                    "crates/cadmpeg-codec-demo/src/lib.rs",
                    "fn f() { u32::from_le_bytes([0; 4]); }\n",
                ),
                (
                    "crates/cadmpeg-protein/src/lib.rs",
                    "fn f() { u32::from_le_bytes([0; 4]); u64::from_be_bytes([0; 8]); }\n",
                ),
            ):
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source, encoding="utf-8")
            old_root = policy.ROOT
            try:
                policy.ROOT = root
                self.assertEqual(len([item for item in policy.check_source() if item.rule == "unapproved_endian_read"]), 3)
            finally:
                policy.ROOT = old_root



class MessageDecisions(unittest.TestCase):
    def lines(self, body: str) -> list[int]:
        source = "fn production() {\n" + body + "\n}\n"
        findings = policy.scan_patterns(policy.ROOT / "source.rs", source)
        return [item.line for item in findings if item.rule == "message_decision"]

    def test_a_decision_from_the_words_is_rejected(self) -> None:
        for body in [
            "losses.retain(|loss| !loss.message.contains(&id));",
            "losses.retain(|loss| loss.code != code || !names(&loss.message, id));",
            "losses.retain(|loss| !cleared.contains(&loss.message));",
            "losses.retain_mut(|loss| self.leaves(&mut loss.message));",
            "let seen = notes.iter().any(|&at| names(&findings[at].message, id));",
            "let seen = notes.iter().any(|held| held.message == note.message);",
            "let seen = text == note.message;",
            "let count = note.message.split(' ').next()?.parse().ok();",
            "let listed = loss.message.as_str().strip_prefix(HEAD);",
            "if names(&report.losses[0].message, id) { keep = false; }",
            "if first && (second || names(&loss.message, id)) { keep = false; }",
            "while names(&loss.message, id) { step(); }",
            "match loss.message.find(':') { Some(_) => keep(), None => drop() }",
            "if loss.message.starts_with(HEAD) { keep = false; }\nloss.message = text;",
            "if names(loss.message.as_str(), id) { keep = false; }",
            "if names(loss.message.clone(), id) { keep = false; }",
            "if names(&*loss.message, id) { keep = false; }",
            "match loss.message.as_str() { HEAD => keep(), _ => drop() }",
            "let listed = matches!(loss.message.as_str(), HEAD | TAIL);",
            "let listed = losses.last()?.message.contains(HEAD);",
            "let listed = first(&losses, at(0)).message.contains(HEAD);",
            "let listed = text == losses.last()?.message;",
            "let listed = loss.message[4..].starts_with(HEAD);",
            "if loss.message.get(..4) == Some(HEAD) { keep = false; }",
            "losses.retain(|loss| loss.code != code || texts.insert(loss.message.clone()));",
            "losses.retain(|loss| texts.insert((loss.code.clone(), loss.message.clone())));",
            "if let Some(id) = id && names(&loss.message, id) { keep = false; }",
            "match loss { _ if names(&loss.message, id) => keep(), _ => drop() }",
        ]:
            with self.subTest(body=body):
                self.assertEqual(self.lines(body), [2])

    def test_each_documented_test_and_predicate_is_reported(self) -> None:
        section = (policy.ROOT / "docs/source-policy.md").read_text().split("## Message text")[1].split("\n## ")[0]
        predicates, tests = [line for line in section.splitlines() if line.startswith(("- In the", "- Anywhere"))]
        predicates = re.findall(r"`(\w+)`", predicates.split("arguments of")[1].split(": each")[0])
        tests, views = tests.split("a call on the text of")[1].split("The text can go through")
        self.assertIn("retain", predicates)
        for name in predicates:
            with self.subTest(predicate=name):
                self.assertEqual(self.lines(f"losses.{name}(|loss| names(&loss.message));"), [2])
        for name in re.findall(r"`(\w+)`", tests):
            with self.subTest(test=name):
                self.assertEqual(self.lines(f"let part = loss.message.{name}(HEAD);"), [2])
        for name in re.findall(r"`(\w+)`", views):
            with self.subTest(view=name):
                self.assertEqual(self.lines(f"let same = loss.message.{name}() == text;"), [2])

    def test_a_rewrite_needs_a_reason_and_an_assignment_is_no_read(self) -> None:
        for body in [
            "if loss.message.contains(HEAD) { loss.message = text; }",
            "if loss.message.ends_with('.') { loss.message.pop(); }",
            "if loss.message.contains(HEAD) { loss.code = OTHER; loss.message = text; }",
            "loss.message = match loss.message.strip_prefix(HEAD) { Some(rest) => rest, None => text };",
        ]:
            with self.subTest(body=body):
                self.assertEqual(self.lines(body), [2])
                self.assertEqual(self.lines("// message-text: the text gets a new head\n" + body), [])
        for body in [
            "loss.message = text;",
            "loss.message = moved(&loss.message, prefix);",
            "losses.retain_mut(|loss| { loss.message = text; loss.message += TAIL; true });",
        ]:
            with self.subTest(body=body):
                self.assertEqual(self.lines(body), [])

    def test_a_reason_admits_the_read_on_the_next_line(self) -> None:
        for body in [
            "for part in loss.message.split('\\n') {{ print(part); }}",
            "let shown = loss.message.split_once('\\n').map_or(loss.message.as_str(), |cut| cut.0);",
            "if width(&loss.message) > 80 {{ wrap(); }}",
            "let shown = loss\n{reason}    .message\n    .split_once(TAIL);",
            "kept\n{reason}    || stated.insert((loss.code.clone(), wrap(loss.message.split_once(TAIL))));",
            "let Some(rest) = loss.message.strip_prefix(HEAD) else {{ return; }};\nloss.message = rest.to_owned();",
        ]:
            with self.subTest(body=body):
                reason = "// message-text: the layout for a terminal\n"
                bare = body.format(reason="")
                noted = body.format(reason=reason)
                self.assertEqual(len(self.lines(bare)), 1)
                self.assertEqual(self.lines(noted if noted != bare else reason + bare), [])

    def test_a_reason_admits_nothing_but_the_next_line(self) -> None:
        reason = "// message-text: the terminal shows the first line only"
        shown = "loss.message.split('\\n').next()"
        for body, expected in [
            (f"match kind {{\n{reason}\nA => print({shown}),\nB => keep = !loss.message.contains(HEAD),\n}}", [5]),
            (f"match kind {{\n{reason}\nA => print({shown}),\n_ if names(&loss.message, id) => withdraw(id),\n}}", [5]),
            (f"match kind {{\nA => keep = !loss.message.contains(HEAD),\n{reason}\nB => print({shown}),\n}}", [3]),
            (f"rows.push(Row {{\n{reason}\ntext: {shown},\nhidden: loss.message.contains(HEAD),\n}});", [5]),
            (f"print(\n{reason}\n{shown},\nother.message.contains(HEAD),\n);", [5]),
            (f"let keep = first\n{reason}\n&& loss.message.ends_with('.')\n&& !other.message.contains(HEAD);", [5]),
            (f"let shown = losses.iter()\n.filter(|loss| !loss.message.contains(HEAD))\n{reason}\n.map(|loss| {shown});", [3]),
            (f"{reason}\nlet a = {shown};\nlet b = {shown};", [4]),
            (f"{reason}\nmatch kind {{\nA => print({shown}),\nB => skip(),\n}}", [2, 4]),
        ]:
            with self.subTest(body=body):
                self.assertEqual(sorted(self.lines(body)), expected)

    def test_a_stale_or_empty_reason_fails(self) -> None:
        self.assertEqual(self.lines("// message-text: the layout\nprint(&loss.message);"), [2])
        self.assertEqual(self.lines("// message-text: the layout\nprint(text);"), [2])
        read = "let shown = loss.message.split_once(TAIL);"
        self.assertEqual(self.lines(f"// message-text:\n{read}"), [3])
        self.assertEqual(self.lines(f"let text = r#\"\n// message-text: no\n\"#; {read}"), [4])

    def test_the_documented_gaps_pass(self) -> None:
        for body in [
            "let text = &loss.message;\nif text.contains(HEAD) { keep = false; }",
            "let hit = losses.iter().map(|loss| &loss.message).any(|text| text.contains(HEAD));",
            "let hit = names(&loss.message);",
            "if let Some(id) = id_in(&loss.message) { drop(id); }",
            "let ids = losses.iter().filter_map(|loss| id_in(&loss.message));",
            "if let HEAD = loss.message.as_str() { keep = false; }",
            "let same = (&a.code, &a.message) == (&b.code, &b.message);",
            "let same = Some(loss.message.as_str()) == expected;",
            "match (loss.code, loss.message.as_str()) { (CODE, HEAD) => keep(), _ => drop() }",
            "if loss.reason.contains(HEAD) || error.to_string().contains(HEAD) { keep = false; }",
        ]:
            with self.subTest(body=body):
                self.assertEqual(self.lines(body), [])

    def test_the_test_support_crate_is_skipped(self) -> None:
        source = "fn helper() { assert!(loss.message.contains(id)); }\n"
        for crate, count in [("cadmpeg-test-support", 0), ("cadmpeg-ir", 1)]:
            findings = policy.scan_patterns(policy.ROOT / f"crates/{crate}/src/losses.rs", source)
            self.assertEqual(len([item for item in findings if item.rule == "message_decision"]), count)

    def test_printing_length_and_order_pass(self) -> None:
        for body in [
            "writeln!(out, \"{}\", loss.message)?;",
            "if verbose { print(&loss.message); }",
            "if let Some(loss) = losses.first() { print(&loss.message); }",
            "ctx.retain_bytes(size(loss.message.len()), WHERE)?;",
            "notes.sort_by(|a, b| a.code.cmp(&b.code).then(a.message.cmp(&b.message)));",
            "let text = losses.iter().map(|loss| loss.message.as_str()).collect();",
            "let refused = Refusal { message: loss.message };",
            "if loss.message.len() > 80 || loss.message.trim().is_empty() { wrap(); }",
            "match loss { _ if verbose => print(&loss.message), _ => skip() }",
            "let part = outer.message().parse();",
            "let same = left.message_id == right.message_id;",
            "// losses.retain(|loss| loss.message.contains(id));",
        ]:
            with self.subTest(body=body):
                self.assertEqual(self.lines(body), [])

    def test_a_type_that_reads_its_own_message_and_a_test_pass(self) -> None:
        self.assertEqual(self.lines("self.message == other"), [])
        source = "#[cfg(test)]\nmod tests {\n    fn t() { assert!(loss.message.contains(id)); }\n}\n"
        self.assertEqual(policy.scan_patterns(policy.ROOT / "source.rs", source), [])
        self.assertFalse(policy.is_production_rs(Path("crates/c/src/records/records_tests/angles.rs")))


class CheckoutLocationTests(unittest.TestCase):
    """The directories that hold the checkout do not classify its files."""

    def check_under(self, parent: str) -> list[policy.Finding]:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name) / parent / "cadmpeg"
        for relative in ("crates/demo/src/lib.rs", "crates/demo/fuzz_targets/target.rs"):
            path = root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("fn f(n: usize) { let _v = vec![0_u8; n]; }\n", encoding="utf-8")
        with patch.object(policy, "ROOT", root):
            findings = [item for item in policy.check_source() if item.rule == "unchecked_vec_repeat"]
            self.assertFalse(policy.is_production_rs(root / "crates/demo/fuzz_targets/target.rs"))
            self.assertTrue(policy.is_production_rs(root / "crates/demo/src/lib.rs"))
        return findings

    def test_checkout_under_src_scans_only_crate_sources(self) -> None:
        findings = self.check_under("src")
        self.assertEqual([item.path for item in findings], ["crates/demo/src/lib.rs"])

    def test_checkout_under_tests_still_scans_crate_sources(self) -> None:
        findings = self.check_under("tests")
        self.assertEqual([item.path for item in findings], ["crates/demo/src/lib.rs"])


class PlacementRules(TempSourceCase):
    def generated_layout(self, *, lines: int = 9, declaration: str = "pub(crate) const LEN: usize = 11;") -> str:
        self.write("docs/layouts/demo.toml", 'schema = 1\nformat = "demo"\n')
        return _pad_lines([
            "// SPDX-License-Identifier: Apache-2.0",
            "//! Byte-offset and value constants generated from `docs/layouts/demo.toml`.",
            declaration,
        ], lines)

    def test_generated_layout_constants_have_a_bounded_larger_limit(self) -> None:
        self.write("crates/demo/src/layout.rs", self.generated_layout())
        with patch.object(policy, "PRODUCTION_LINE_LIMIT", 4), patch.object(policy, "GENERATED_LAYOUT_LINE_LIMIT", 10):
            self.assertEqual(self.findings("production_size"), [])
            self.write("crates/demo/src/layout.rs", self.generated_layout(lines=11))
            self.assertEqual([finding.path for finding in self.findings("production_size")], ["crates/demo/src/layout.rs"])

    def test_authored_layouts_keep_the_ordinary_limit(self) -> None:
        self.write("crates/demo/src/layout.rs", self.generated_layout(declaration="fn authored() {}"))
        with patch.object(policy, "PRODUCTION_LINE_LIMIT", 4):
            self.assertEqual([finding.path for finding in self.findings("production_size")], ["crates/demo/src/layout.rs"])

    def test_layout_provenance_and_file_name_are_required(self) -> None:
        source = self.generated_layout()
        self.write("crates/demo/src/other.rs", source)
        self.write("crates/demo/src/layout.rs", source.replace("demo.toml", "missing.toml"))
        with patch.object(policy, "PRODUCTION_LINE_LIMIT", 4):
            self.assertEqual({finding.path for finding in self.findings("production_size")}, {"crates/demo/src/other.rs", "crates/demo/src/layout.rs"})

    def test_generated_layouts_keep_other_policy_checks(self) -> None:
        self.write("crates/demo/src/layout.rs", self.generated_layout(declaration="#[allow(dead_code)]\npub(crate) const LEN: usize = 11;"))
        self.assertEqual([finding.path for finding in self.findings("lint_suppression")], ["crates/demo/src/layout.rs"])

    def test_production_cfg_is_not_test_placement_or_excluded_from_size(self) -> None:
        self.write("crates/demo/src/lib.rs", '\n'.join([
            '#[cfg(not(test))]', '#[path = "prod.rs"]', 'mod prod;',
            '#[cfg(any(feature = "examples", test))]',
            '#[path = "examples.rs"]', 'mod examples;', '',
        ]))
        self.write("crates/demo/src/prod.rs",
                   "#[cfg(not(test))]\nfn prod() {\n    work();\n}\n")
        self.write("crates/demo/src/examples.rs", "fn example() {}\n")
        self.assertEqual(self.findings("test_path_include"), [])
        with patch.object(policy, "PRODUCTION_LINE_LIMIT", 3):
            oversized = self.findings("production_size")
        self.assertIn("crates/demo/src/prod.rs", [f.path for f in oversized])

    def test_root_router_but_not_nested_tests(self) -> None:
        self.write("crates/demo/src/lib.rs", "#[cfg(test)]\nmod tests;\nmod foo;\n")
        self.write("crates/demo/src/foo.rs", "#[cfg(test)]\nmod tests;\n")
        self.write("crates/demo/src/tests.rs", _pad_lines(["mod router_only;"], 2001))
        self.write("crates/demo/src/foo/tests.rs", _pad_lines(["fn helper() {}"], 2001))
        self.assertEqual([f.path for f in self.findings("crate_root_tests")], ["crates/demo/src/tests.rs"])
        self.assertEqual({f.path for f in self.findings("test_size")}, {
            "crates/demo/src/tests.rs", "crates/demo/src/foo/tests.rs",
        })

    def test_path_includes_follow_test_only_ancestry(self) -> None:
        self.write("crates/demo/src/lib.rs", "")
        self.write("crates/demo/src/tests.rs", '\n'.join([
            '#[path = "integration_tests.rs"]', 'mod integration_tests;',
            'mod nested {', '    #[path =', '        "bytes.rs"', '    ]',
            '    mod bytes;', '}', '',
        ]))
        self.write("crates/demo/src/integration_tests.rs", "fn smoke() {}\n")
        self.write("crates/demo/src/bytes.rs", _pad_lines(["fn helper() {}"], 2001))
        includes = self.findings("test_path_include")
        self.assertEqual([(f.path, f.line) for f in includes], [
            ("crates/demo/src/tests.rs", 1), ("crates/demo/src/tests.rs", 4),
        ])
        self.assertIn("integration_tests.rs", includes[0].message)
        self.assertIn("bytes.rs", includes[1].message)
        self.assertEqual([f.path for f in self.findings("test_size")], ["crates/demo/src/bytes.rs"])

    def test_feature_gated_non_test_path_is_allowed(self) -> None:
        self.write("crates/demo/src/lib.rs", '\n'.join([
            '#[cfg(feature = "fuzzing")]', '#[path = "fuzzing.rs"]', 'pub mod fuzz;',
            '#[cfg(test)]', '#[path = "unit.rs"]', 'mod tests;', '',
        ]))
        self.write("crates/demo/src/fuzzing.rs", "pub fn fuzz() {}\n")
        self.write("crates/demo/src/unit.rs", "fn helper() {}\n")
        findings = self.findings("test_path_include")
        self.assertEqual([(f.path, f.line) for f in findings], [("crates/demo/src/lib.rs", 4)])
        self.assertIn("unit.rs", findings[0].message)

    def test_semantic_dirs_integration_support_and_golden_exclusion(self) -> None:
        self.write("crates/demo/src/lib.rs", "#[cfg(test)]\nmod golden_tests;\nmod foo;\n")
        self.write("crates/demo/src/foo.rs", "#[cfg(test)]\nmod tests;\n")
        self.write("crates/demo/src/foo/tests.rs", "mod parsing;\n")
        paths = ["crates/demo/src/foo/tests/parsing.rs",
                 "crates/demo/src/integration_tests.rs", "crates/demo/src/test_support.rs"]
        for path in paths:
            self.write(path, _pad_lines(["fn helper() {}"], 2001))
        self.write("crates/demo/src/golden_tests.rs", _pad_lines(["fn golden() {}"], 2501))
        self.assertEqual({f.path for f in self.findings("test_size")}, set(paths))

    def test_inline_test_module_uses_module_span(self) -> None:
        text = "\n".join(["fn prod() {}", "#[cfg(test)]", "mod tests {"]
                         + [f"    // filler {i}" for i in range(1998)] + ["}"])
        self.write("crates/demo/src/lib.rs", text + "\n")
        findings = self.findings("test_size")
        self.assertEqual([(f.path, f.line) for f in findings], [("crates/demo/src/lib.rs", 2)])
        self.assertEqual(findings[0].message, "Inline test module tests has 2001 lines; limit is 2000.")

    def test_exact_boundaries_and_no_trailing_newline(self) -> None:
        # The boundary is the limit the module states, so the test patches both
        # limits down and states the same two facts over four lines: a file at
        # the limit is clean, and a file one line past it is named whether or
        # not it ends with a newline.
        self.write("crates/demo/src/lib.rs", "mod prod;\n")
        with patch.object(policy, "PRODUCTION_LINE_LIMIT", 4), \
                patch.object(policy, "TEST_LINE_LIMIT", 3):
            self.write("crates/demo/src/prod.rs", _pad_lines(["fn prod() {}"], 4))
            self.write("crates/demo/src/test_support.rs",
                       _pad_lines(["fn helper() {}"], 3, trailing_newline=False))
            self.assertEqual(policy.check_source(), [])
            self.write("crates/demo/src/prod.rs",
                       _pad_lines(["fn prod() {}"], 5, trailing_newline=False))
            self.write("crates/demo/src/test_support.rs",
                       _pad_lines(["fn helper() {}"], 4, trailing_newline=False))
            self.assertEqual([(f.rule, f.path, f.line) for f in policy.check_source()], [
                ("production_size", "crates/demo/src/prod.rs", 1),
                ("test_size", "crates/demo/src/test_support.rs", 1),
            ])

    def test_split_files_are_still_checked(self) -> None:
        self.write("crates/demo/src/lib.rs", "#[cfg(test)]\nmod tests;\n")
        self.write("crates/demo/src/tests.rs", _pad_lines(["fn all_in_one() {}"], 5000))
        self.assertEqual(len(self.findings("test_size")), 1)
        self.write("crates/demo/src/tests.rs", '\n'.join([
            '#[path = "part_a.rs"]', 'mod part_a;',
            '#[path = "part_b.rs"]', 'mod part_b;', '',
        ]))
        self.write("crates/demo/src/part_a.rs", _pad_lines(["fn a() {}"], 2500))
        self.write("crates/demo/src/part_b.rs", _pad_lines(["fn b() {}"], 2500))
        self.assertEqual({f.path for f in self.findings("test_size")}, {
            "crates/demo/src/part_a.rs", "crates/demo/src/part_b.rs",
        })

    def test_cargo_tests_are_checked(self) -> None:
        self.write("crates/demo/src/lib.rs", "")
        self.write("crates/demo/tests/smoke.rs", _pad_lines(["fn smoke() {}"], 2001))
        self.assertEqual([f.path for f in self.findings("test_size")], ["crates/demo/tests/smoke.rs"])


class ModuleVisibility(TempSourceCase):
    def test_private_inner_module_cannot_grant_crate_reach(self) -> None:
        self.write("crates/demo/src/lib.rs", "pub mod outer;\n")
        self.write("crates/demo/src/outer.rs", "mod inner;\n")
        self.write("crates/demo/src/outer/inner.rs", '\n'.join([
            "pub(crate) fn wide() {}", "pub(crate) const WIDE: u8 = 1;",
            "pub(crate) static ALSO: u8 = 1;", "pub(super) fn narrow() {}", "",
        ]))
        findings = self.findings("overwide_module_visibility")
        self.assertEqual([(f.path, f.line) for f in findings], [
            ("crates/demo/src/outer/inner.rs", 1),
            ("crates/demo/src/outer/inner.rs", 2),
            ("crates/demo/src/outer/inner.rs", 3),
        ])
        self.assertIn("outer::inner", findings[0].message)
        self.assertIn("crate::outer", findings[0].message)

    def test_reach_the_declaration_chain_grants_is_accepted(self) -> None:
        # A private module of the crate root: the root's subtree is the whole crate.
        self.write("crates/demo/src/lib.rs", "mod inner;\npub mod outer;\n")
        self.write("crates/demo/src/inner.rs", "pub(crate) fn wide() {}\n")
        # A `pub` chain keeps the parent's reach, and `pub(crate)` widens to it.
        self.write("crates/demo/src/outer.rs", "pub mod shown;\npub(crate) mod lifted;\n")
        self.write("crates/demo/src/outer/shown.rs", "pub(crate) fn wide() {}\n")
        self.write("crates/demo/src/outer/lifted.rs", "pub(crate) fn wide() {}\n")
        self.assertEqual(self.findings("overwide_module_visibility"), [])

    def test_marker_wider_than_a_deeper_cap_is_reported(self) -> None:
        self.write("crates/demo/src/lib.rs", "pub mod a;\n")
        self.write("crates/demo/src/a.rs", "mod b;\n")
        self.write("crates/demo/src/a/b.rs", "mod c;\n")
        self.write("crates/demo/src/a/b/c.rs", '\n'.join([
            "pub(in crate::a) fn wide() {}", "pub(in crate::a::b) fn exact() {}",
            "pub(super) fn narrow() {}", "",
        ]))
        findings = self.findings("overwide_module_visibility")
        self.assertEqual([(f.path, f.line) for f in findings], [
            ("crates/demo/src/a/b/c.rs", 1),
        ])

    def test_forms_the_compiler_can_require_stay_outside_the_rule(self) -> None:
        self.write("crates/demo/src/lib.rs", "pub mod outer;\n")
        self.write("crates/demo/src/outer.rs", "mod inner;\n")
        self.write("crates/demo/src/outer/inner.rs", '\n'.join([
            "pub(crate) struct Held {", "    pub(crate) field: u8,", "}",
            "pub(crate) enum Tag { One }", "pub(crate) type Alias = u8;",
            "impl Held {", "    pub(crate) fn reached(&self) -> u8 {", "        self.field",
            "    }", "}", "#[cfg(test)]", "pub(crate) fn gated() {}", "",
        ]))
        self.assertEqual(self.findings("overwide_module_visibility"), [])

    def test_a_reexported_module_keeps_the_reach_the_reexport_grants(self) -> None:
        self.write("crates/demo/src/lib.rs", "pub mod outer;\n")
        self.write("crates/demo/src/outer.rs", "mod inner;\npub(crate) use inner::wide;\n")
        self.write("crates/demo/src/outer/inner.rs", "pub(crate) fn wide() {}\n")
        self.assertEqual(self.findings("overwide_module_visibility"), [])


class EndianExceptions(TempSourceCase):
    def test_literal_cannot_supply_an_exception(self) -> None:
        self.write("crates/demo/src/lib.rs", '''fn f() {
    let text = r#"
// endian-exception: reconstructed-scalar
"#; f64::from_be_bytes(raw);
}
''')
        self.assertEqual(len(self.findings("unapproved_endian_read")), 1)
        self.assertEqual(self.findings("endian_exception"), [])

    def test_exception_does_not_admit_another_call(self) -> None:
        self.write("crates/demo/src/lib.rs", """fn f() {
    // endian-exception: reconstructed-scalar
    f64::from_be_bytes(raw);
    u32::from_le_bytes(raw);
}
""")
        self.assertEqual([f.line for f in self.findings("unapproved_endian_read")], [4])
        self.assertEqual(self.findings("endian_exception"), [])

    def test_stale_or_unknown_exception_fails(self) -> None:
        for reason, following in [("reconstructed-scalar", "0;"), ("typo", "f64::from_be_bytes(raw);")]:
            self.write("crates/demo/src/lib.rs", f"fn f() {{\n// endian-exception: {reason}\n{following}\n}}\n")
            self.assertEqual(len(self.findings("endian_exception")), 1)


class DiscardedValues(TempSourceCase):
    def test_an_unmarked_discard_is_named(self) -> None:
        self.write("crates/demo/src/lib.rs", "fn f() {\n    let _ = g();\n}\n")
        findings = self.findings("discarded_value")
        self.assertEqual([(f.path, f.line) for f in findings],
                         [("crates/demo/src/lib.rs", 2)])
        self.assertIn("discarded-value", findings[0].message)

    def test_a_typed_discard_is_named(self) -> None:
        self.write("crates/demo/src/lib.rs", "fn f() {\n    let _: u32 = g();\n}\n")
        self.assertEqual([f.line for f in self.findings("discarded_value")], [2])

    def test_a_reason_admits_exactly_one_discard(self) -> None:
        self.write("crates/demo/src/lib.rs", """fn f() {
    // discarded-value: the call's refusal is the whole effect
    let _ = g();
    let _ = h();
}
""")
        self.assertEqual([f.line for f in self.findings("discarded_value")], [4])

    def test_a_stale_or_empty_reason_fails(self) -> None:
        for reason, following in [("the answer has no reader", "0;"), ("", "let _ = g();")]:
            self.write("crates/demo/src/lib.rs",
                       f"fn f() {{\n// discarded-value: {reason}\n    {following}\n}}\n")
            self.assertEqual(len(self.findings("discarded_value")), 1)

    def test_a_literal_cannot_supply_a_reason(self) -> None:
        self.write("crates/demo/src/lib.rs", '''fn f() {
    let text = r#"
// discarded-value: not a reason
"#; let _ = g();
}
''')
        self.assertEqual([f.line for f in self.findings("discarded_value")], [4])

    def test_a_declared_fuzz_entry_point_is_outside_the_rule(self) -> None:
        self.write("crates/demo/src/fuzz.rs", "pub fn run(data: &[u8]) {\n    let _ = g(data);\n}\n")
        self.assertEqual([f.line for f in self.findings("discarded_value")], [2])
        with patch.object(policy, "DISCARD_EXEMPT_FILES",
                          {"crates/demo/src/fuzz.rs": "the fuzzer reads the crash, never the value"}):
            self.assertEqual(self.findings("discarded_value"), [])

    def test_a_cfg_test_discard_is_not_production(self) -> None:
        self.write("crates/demo/src/lib.rs",
                   "#[cfg(test)]\nmod tests {\n    fn t() {\n        let _ = g();\n    }\n}\n")
        self.assertEqual(self.findings("discarded_value"), [])


class AuthoringPaths(TempSourceCase):
    PATH = "/home/author/project/target/debug/deps/libdemo.rlib"

    def test_every_text_record_suffix_is_scanned(self) -> None:
        for name in (
            "docs/audits/run/evidence/probe.command",
            "docs/audits/run/evidence/probe.log",
            "docs/audits/run/evidence/probe.exit",
            "docs/audits/run/notes.md",
            "docs/audits/run/sources.json",
            "crates/demo/src/lib.rs",
        ):
            with self.subTest(name=name):
                path = self.write(name, f"rustc --extern demo={self.PATH}\n")
                findings = self.findings("authoring_path")
                self.assertEqual([(f.path, f.line) for f in findings], [(name, 1)])
                self.assertIn("/home/author/", findings[0].message)
                path.unlink()

    def test_work_and_side_prefixes(self) -> None:
        for prefix in ("/work/", "/side", "/side2/"):
            with self.subTest(prefix=prefix):
                path = prefix + "synthetic/template.svg"
                self.write("docs/synthetic.md", f'<File name="{path}"/>\n')
                self.assertEqual(len(self.findings("authoring_path")), 1)
                self.write("docs/synthetic.md", f"https://example.invalid{path}\n")
                self.assertEqual(self.findings("authoring_path"), [])

    def test_a_relative_path_and_a_url_segment_are_not_authoring_paths(self) -> None:
        self.write(
            "docs/audits/run/evidence/probe.command",
            "rustc --extern demo=target/debug/deps/libdemo.rlib\n"
            "# see https://example.invalid/home/user/page\n",
        )
        self.assertEqual(self.findings("authoring_path"), [])


class SourcePolicyCommand(TempSourceCase):
    def run_check(self, *args: str) -> tuple[int, str]:
        output = io.StringIO()
        with redirect_stdout(output):
            result = policy.main(list(args))
        return result, output.getvalue()

    def test_authoring_only_reports_document_paths(self) -> None:
        self.write('docs/example.md', '/home/author/work/example\n')
        self.write('crates/demo/src/lib.rs', 'fn f() { let x = 1e-9; }\n')
        result, output = self.run_check('--authoring-paths-only', '--json')
        self.assertEqual(result, 1)
        self.assertEqual([finding['rule'] for finding in json.loads(output)['findings']],
                         ['authoring_path'])

    def test_crate_filter_keeps_only_selected_crate_findings(self) -> None:
        self.write("crates/demo/src/lib.rs", "fn f() { let x = 1e-9; }\n")
        self.write("crates/other/src/lib.rs", "fn f() { let x = 1e-8; }\n")
        result, output = self.run_check("--json", "--crate", "demo")
        self.assertEqual(result, 1)
        self.assertEqual([item["path"] for item in json.loads(output)["findings"]],
                         ["crates/demo/src/lib.rs"])
        result, output = self.run_check("--json", "--crate", "demo", "--crate", "other")
        self.assertEqual(result, 1)
        self.assertEqual(len(json.loads(output)["findings"]), 2)

    def test_unknown_crate_filter_is_rejected(self) -> None:
        with patch("sys.stderr", new=io.StringIO()), self.assertRaises(SystemExit) as error:
            self.run_check("--crate", "absent")
        self.assertEqual(error.exception.code, 2)

    def test_clean_source_needs_no_git_or_ledger(self) -> None:
        self.write("crates/demo/src/lib.rs", "fn f() {}\n")
        self.assertEqual(self.run_check(), (0, "source-policy: ok\n"))
        result, output = self.run_check("--json")
        self.assertEqual(result, 0)
        self.assertEqual(json.loads(output), {"status": "ok", "findings": []})

    def test_json_and_text_locate_each_pattern(self) -> None:
        self.write("crates/demo/src/lib.rs", """fn f() {
    let x = 1e-9;
    let x = vec![0; count];
}
""")
        result, output = self.run_check("--json")
        self.assertEqual(result, 1)
        findings = json.loads(output)["findings"]
        self.assertEqual([(f["rule"], f["line"]) for f in findings], [
            ("bare_tolerance", 2), ("unchecked_vec_repeat", 3),
        ])
        self.assertTrue(all(f["path"] == "crates/demo/src/lib.rs" and f["message"] for f in findings))
        result, output = self.run_check()
        self.assertEqual(result, 1)
        self.assertIn("crates/demo/src/lib.rs:2: bare_tolerance:", output)

    def test_removed_migration_options_are_rejected(self) -> None:
        for args in (["--base", "HEAD"], ["--update"]):
            with patch("sys.stderr", new=io.StringIO()), self.assertRaises(SystemExit) as error:
                policy.main(args)
            self.assertEqual(error.exception.code, 2)


class EvaluationRefusals(TempSourceCase):
    def scan(self, body: str, *, declarations: str = "", imports: str = ""):
        evaluator = self.write("crates/cadmpeg-ir/src/eval.rs", """
pub fn curve_point(x: f64) -> Result<Point, EvaluationFailure<Point>> { todo!() }
pub mod admitted {
    pub fn surface_point(x: f64) -> Result<Result<Point, EvaluationFailure<Point>>, CodecError> { todo!() }
}
""")
        consumer = self.write("crates/demo/src/lib.rs", imports + declarations + "\nfn route() {\n" + body + "\n}\n")
        return policy.scan_evaluation_refusals({
            evaluator: evaluator.read_text(), consumer: consumer.read_text(),
        })

    def test_evaluation_refusal_rejects_each_dropping_method(self) -> None:
        for method in sorted(policy.EVALUATION_DROPS):
            with self.subTest(method=method):
                findings = self.scan(f"cadmpeg_ir::eval::curve_point(0.).{method}(fallback);")
                self.assertEqual(len(findings), 1)
                self.assertEqual(findings[0].rule, "evaluation_refusal")
                self.assertIn("." + method, findings[0].message)

    def test_evaluation_refusal_tracks_bound_and_mapped_results(self) -> None:
        for body in [
            "let value = cadmpeg_ir::eval::curve_point(0.); value.ok();",
            "let value = cadmpeg_ir::eval::curve_point(0.).map(|point| point.x); value.is_err();",
            "(cadmpeg_ir::eval::curve_point(0.)).ok()?;",
            "cadmpeg_ir::eval::curve_point(0.).map_err(|_| malformed());",
            "cadmpeg_ir::eval::curve_point(0.).map_err(|failure| malformed());",
            "cadmpeg_ir::eval::curve_point(0.).map_err(|_failure| malformed());",
            "cadmpeg_ir::eval::curve_point(0.).map_err(move |_| malformed());",
            "cadmpeg_ir::eval::curve_point(0.).map_err(|failure: EvaluationFailure<Point>| EvaluationFailure::NoValue);",
            "cadmpeg_ir::eval::admitted::surface_point(0.)?.ok();",
            "match cadmpeg_ir::eval::admitted::surface_point(0.) { Ok(inner) => inner.ok(), Err(CodecError::ResourceLimit(limit)) => return Err(limit.into()), Err(_) => None }",
        ]:
            with self.subTest(body=body):
                self.assertEqual(len(self.scan(body)), 1)

    def test_evaluation_refusal_rejects_patterns_and_iterators(self) -> None:
        for body in [
            "if let Ok(point) = cadmpeg_ir::eval::curve_point(0.) { use_point(point); }",
            "let Ok(point) = cadmpeg_ir::eval::curve_point(0.) else { return None; };",
            "while let Ok(point) = cadmpeg_ir::eval::curve_point(0.) { use_point(point); }",
            "if let Err(_) = cadmpeg_ir::eval::curve_point(0.) { return false; }",
            "matches!(cadmpeg_ir::eval::curve_point(0.), Ok(_));",
            "matches!(cadmpeg_ir::eval::curve_point(0.), Err(..));",
            "match cadmpeg_ir::eval::curve_point(0.) { Ok(point) => Some(point), Err(_) => None }",
            "match cadmpeg_ir::eval::curve_point(0.) { Ok(point) => Some(point), _ => None }",
            "match cadmpeg_ir::eval::curve_point(0.) { Err(EvaluationFailure::ResourceLimit(limit)) => None, _ => None }",
            "match cadmpeg_ir::eval::curve_point(0.) { Err(EvaluationFailure::ResourceLimit(limit)) => Err(CodecError::InvalidInput(limit.to_string())), _ => None }",
            "match cadmpeg_ir::eval::curve_point(0.) { Ok(_) | Err(_) => None }",
            "match cadmpeg_ir::eval::curve_point(0.) { _ if condition => None, _ => None }",
            "match cadmpeg_ir::eval::curve_point(0.) { Err(_) => None, Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit) }",
            "items.flat_map(|item| cadmpeg_ir::eval::curve_point(item));",
            "items.flat_map(cadmpeg_ir::eval::curve_point);",
            "items.map(cadmpeg_ir::eval::curve_point).flatten();",
            "items.filter_map(|item| cadmpeg_ir::eval::curve_point(item).ok());",
            "items.find_map(|item| cadmpeg_ir::eval::curve_point(item).ok());",
            "items.map(|item| cadmpeg_ir::eval::curve_point(item)).flatten();",
        ]:
            with self.subTest(body=body):
                self.assertEqual(len(self.scan(body)), 1)

    def test_evaluation_refusal_accepts_propagation_and_finite_conversion(self) -> None:
        for body in [
            "cadmpeg_ir::eval::curve_point(0.)?;",
            "cadmpeg_ir::eval::admitted::surface_point(0.)??;",
            "finite_or_refusal(cadmpeg_ir::eval::curve_point(0.))?;",
            "let value = finite_or_refusal(cadmpeg_ir::eval::curve_point(0.))?; if let Some(point) = value {}",
            "match cadmpeg_ir::eval::curve_point(0.) { Ok(p) => Some(p), Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()), Err(_) => None }",
            "match cadmpeg_ir::eval::curve_point(0.) { Ok(p) => Some(p), Err(failure) => failure.non_finite()? }",
            "cadmpeg_ir::eval::curve_point(0.).map_err(|failure| match failure { EvaluationFailure::ResourceLimit(limit) => CodecError::ResourceLimit(limit), _ => malformed() })?;",
            "items.map(|item| cadmpeg_ir::eval::curve_point(item)).collect::<Result<Vec<_>, _>>()?;",
        ]:
            with self.subTest(body=body):
                self.assertEqual(self.scan(body), [])

    def test_evaluation_refusal_discovers_new_functions_and_methods(self) -> None:
        declarations = """
fn new_evaluator() -> Result<Point, EvaluationFailure<Point>> { todo!() }
struct NewEvaluator;
impl NewEvaluator {
    fn new() -> Self { Self }
    fn point(&self) -> Result<Point, EvaluationFailure<Point>> { todo!() }
    fn reader(&self) { self.point().ok(); }
}
fn borrowed<'a>(evaluator: &'a mut NewEvaluator) { evaluator.point().ok(); }
fn make_evaluator() -> Result<NewEvaluator, OtherError> { todo!() }
"""
        for body in [
            "new_evaluator().ok();",
            "let evaluator = NewEvaluator::new(); evaluator.point().ok();",
            "let evaluator = make_evaluator()?; evaluator.point().ok();",
            "let evaluator = NewEvaluator::new(); let value = evaluator.point(); value.ok();",
            "let evaluator = NewEvaluator::new(); (evaluator.point()).ok();",
            "NewEvaluator::new().point().ok();",
            "new_evaluator::<Point>().map::<Point>(|point| point).ok();",
            "NewEvaluator::point(&evaluator).ok();",
            "items.flat_map(NewEvaluator::point);",
        ]:
            with self.subTest(body=body):
                self.assertEqual(len(self.scan(body, declarations=declarations)), 3)

    def test_evaluation_refusal_resolves_imports_without_same_name_false_positives(self) -> None:
        for imports, call in [
            ("use cadmpeg_ir::eval::curve_point;", "curve_point(0.)"),
            ("use cadmpeg_ir::eval::{curve_point as sample};", "sample(0.)"),
            ("use cadmpeg_ir::{eval as evaluator};", "evaluator::curve_point(0.)"),
        ]:
            with self.subTest(imports=imports):
                self.assertEqual(len(self.scan(call + ".ok();", imports=imports)), 1)
        self.assertEqual(self.scan("curve_point(0.).ok();", declarations="fn curve_point(x: f64) -> Result<Point, OtherError> { todo!() }"), [])
        self.assertEqual(self.scan("other::curve_point(0.).ok();"), [])

    def test_evaluation_refusal_accepts_retained_resource_carriers_and_returning_guards(self) -> None:
        declarations = """
struct Evaluation { resource: Option<ResourceLimit> }
impl Evaluation {
    fn resource(limit: ResourceLimit) -> Self { Self { resource: Some(limit) } }
}
fn resource(limit: ResourceLimit) -> Evaluation { Evaluation { resource: Some(limit) } }
"""
        for body in [
            "match cadmpeg_ir::eval::curve_point(0.) { Err(EvaluationFailure::ResourceLimit(limit)) => Some(Evaluation::resource(limit)), _ => None }",
            "match cadmpeg_ir::eval::curve_point(0.) { Err(EvaluationFailure::ResourceLimit(limit)) => Some(resource(limit)), _ => None }",
            "let radial = cadmpeg_ir::eval::curve_point(0.); if let Err(EvaluationFailure::ResourceLimit(limit)) = &radial { return Some(Evaluation::resource(*limit)); } match radial { Ok(point) => Some(point), Err(_) => None }",
        ]:
            with self.subTest(body=body):
                self.assertEqual(self.scan(body, declarations=declarations), [])
        self.assertEqual(len(self.scan("let radial = cadmpeg_ir::eval::curve_point(0.); if let Err(EvaluationFailure::ResourceLimit(limit)) = &radial { let saved = Some(Evaluation::resource(*limit)); } match radial { Ok(point) => Some(point), Err(_) => None }", declarations=declarations)), 1)

    def test_evaluation_refusal_accepts_carriers_of_an_evaluation_refusal(self) -> None:
        declarations = """
struct Evaluation { refusal: Option<EvaluationRefusal> }
impl Evaluation {
    fn refused(refusal: impl Into<EvaluationRefusal>) -> Self {
        let refusal = refusal.into();
        Self { refusal: Some(refusal) }
    }
}
fn dropped(refusal: impl Into<EvaluationRefusal>) -> Evaluation { Evaluation { refusal: None } }
"""
        for body in [
            "match cadmpeg_ir::eval::curve_point(0.) { Err(EvaluationFailure::ResourceLimit(limit)) => Some(Evaluation::refused(limit)), _ => None }",
            "let radial = cadmpeg_ir::eval::curve_point(0.); if let Err(EvaluationFailure::ResourceLimit(limit)) = &radial { return Some(Evaluation::refused(*limit)); } match radial { Ok(point) => Some(point), Err(_) => None }",
        ]:
            with self.subTest(body=body):
                self.assertEqual(self.scan(body, declarations=declarations), [])
        self.assertEqual(len(self.scan("match cadmpeg_ir::eval::curve_point(0.) { Err(EvaluationFailure::ResourceLimit(limit)) => Some(dropped(limit)), _ => None }", declarations=declarations)), 1)

    def test_evaluation_refusal_respects_binding_scope_and_shadowing(self) -> None:
        self.assertEqual(len(self.scan("let value = cadmpeg_ir::eval::curve_point(0.); { let value = other(); value.ok(); } value.ok();")), 1)
        self.assertEqual(self.scan("{ let value = cadmpeg_ir::eval::curve_point(0.); } let value = other(); value.ok();"), [])

    def test_evaluation_refusal_masks_tests_comments_and_strings(self) -> None:
        body = '''
// cadmpeg_ir::eval::curve_point(0.).ok();
let text = "cadmpeg_ir::eval::curve_point(0.).ok()";
#[cfg(test)] fn test_only() { cadmpeg_ir::eval::curve_point(0.).ok(); }
'''
        self.assertEqual(self.scan(body), [])


class SaturatingArithmetic(TempSourceCase):
    def test_saturating_calls_require_checked_branches(self) -> None:
        self.write("crates/demo/src/lib.rs", """fn f() {
    count.saturating_add(1);
    usize::saturating_mul(count, 2);
    NonZeroU32::MIN.saturating_add(1);
    count.saturating_sub
        (1);
}
""")
        self.assertEqual([f.line for f in self.findings("saturating_arithmetic")], [2, 3, 4, 5])

    def test_saturating_path_values_require_checked_branches(self) -> None:
        self.write("crates/demo/src/lib.rs", """fn f() {
    sizes.fold(0usize, usize::saturating_add);
    sizes.fold(0_u64, core::primitive::u64::saturating_mul);
    usize::saturating_sub(count, 1);
    sizes.try_fold(0usize, usize::checked_add);
}
""")
        self.assertEqual([f.line for f in self.findings("saturating_arithmetic")], [2, 3, 4])

    def test_checked_arithmetic_and_test_code_are_exempt(self) -> None:
        self.write("crates/demo/src/lib.rs", """fn f() {
    count.checked_add(1).ok_or(error)?;
    // count.saturating_add(1);
    let text = "count.saturating_mul(2)";
}
#[cfg(test)] mod tests { fn f() { count.saturating_sub(1); } }
""")
        self.assertEqual(self.findings("saturating_arithmetic"), [])


class WrappingArithmetic(TempSourceCase):
    def test_marker_admits_only_one_next_line_call(self) -> None:
        self.write("crates/demo/src/lib.rs", """fn f() {
    // wrapping-exception: checksum is an eight-bit modular sum
    sum = sum.wrapping_add(byte);
    sum = sum.wrapping_add(byte);
    // wrapping-exception: two calls are not one operation
    sum = sum.wrapping_add(byte).wrapping_add(byte);
}
""")
        self.assertEqual([f.line for f in self.findings("wrapping_arithmetic")], [4, 6, 6])
        self.assertEqual([f.line for f in self.findings("wrapping_exception")], [5])

    def test_empty_stale_inline_and_literal_reasons_grant_nothing(self) -> None:
        for reason in ["// wrapping-exception: ", "// wrapping-exception: checksum\n\n",
                       'let s = "// wrapping-exception: checksum";',
                       "let n = 0; // wrapping-exception: checksum"]:
            self.write("crates/demo/src/lib.rs", f"fn f() {{\n{reason}\nsum.wrapping_add(byte);\n}}\n")
            self.assertEqual(len(self.findings("wrapping_arithmetic")), 1)
        self.assertEqual(len(self.findings("wrapping_exception")), 0)

    def test_test_only_markers_and_calls_are_exempt(self) -> None:
        self.write("crates/demo/src/lib.rs", """#[cfg(test)] mod tests {
    // wrapping-exception: stale marker in a test
    fn f() { sum.wrapping_add(byte); }
}
fn f() { count.checked_sub(1); }
""")
        self.assertEqual(self.findings("wrapping_arithmetic"), [])
        self.assertEqual(self.findings("wrapping_exception"), [])


class PlatformLibm(TempSourceCase):
    def test_method_and_path_forms_fail_in_a_portable_crate(self) -> None:
        self.write("crates/cadmpeg-tessellate/src/lib.rs", """fn f(x: f64) -> f64 {
    let a = x.sin();
    let b = x
        .hypot(a);
    [a, b].into_iter().fold(0.0, f64::hypot)
}
""")
        self.assertEqual([f.line for f in self.findings("platform_libm")], [2, 4, 5])

    def test_portable_exact_and_associated_calls_pass(self) -> None:
        self.write("crates/cadmpeg-ir/src/lib.rs", """fn f(x: f64, y: FiniteReal) -> f64 {
    let a = x.portable_sin() + x.sqrt() + x.abs();
    let b = FiniteReal::atan2(y, y);
    libm::cos(a)
}
""")
        self.assertEqual(self.findings("platform_libm"), [])

    def test_other_crates_and_test_code_are_exempt(self) -> None:
        self.write("crates/cadmpeg-codec-step/src/lib.rs", "fn f(x: f64) -> f64 { x.sin() }\n")
        self.write("crates/cadmpeg-codec-usd/src/lib.rs", """#[cfg(test)] mod tests {
    fn f(x: f64) -> f64 { x.sin() }
}
""")
        self.assertEqual(self.findings("platform_libm"), [])


class IntegerLimitDefaults(TempSourceCase):
    def test_combinators_qualified_types_and_closure_bindings(self) -> None:
        expressions = [
            "value.map_or(u64::MAX, identity)",
            "value.map_or_else(|error| i16::MIN, identity)",
            "value.unwrap_or_else(|error: Error| usize::MAX)",
            "value.map_or_else(move || { core::primitive::u32::MAX }, identity)",
            "value.unwrap_or_else(|error| -> u64 { return <u64>::MAX; })",
            "value.map_or((::std::primitive::isize::MIN), identity)",
            "value.map_or_else(|(_, error)| { std::u8::MAX }, identity)",
            "value.unwrap_or::<u32>(u32::MAX)",
            "value.unwrap_or_else(|error: Result<A, B>| u64::MAX)",
            "value.map_or_else(|(A | B)| u32::MIN, identity)",
        ]
        for expression in expressions:
            with self.subTest(expression=expression):
                self.write("crates/demo/src/lib.rs", f"fn f() {{ {expression}; }}")
                self.assertEqual(len(self.findings("integer_clamp")), 1)

    def test_bounds_in_success_arm_and_nonbound_defaults_are_not_clamps(self) -> None:
        self.write("crates/demo/src/lib.rs", """fn f() {
    value.map_or(0, |_| u64::MAX);
    value.unwrap_or_else(|error| refuse(error, u64::MAX));
    value.map_or_else(|| limit, identity);
    value.map_or(Some(NonZeroU32::MIN), identity);
    value.map_or(native::MAX_RECORDS, identity);
}
""")
        self.assertEqual(self.findings("integer_clamp"), [])

    def test_multiline_closures_report_the_method_line(self) -> None:
        self.write("crates/demo/src/lib.rs", """fn f() {
    value.map_or_else(
        |error| {
            u64::MAX
        },
        identity,
    );
}
""")
        self.assertEqual([f.line for f in self.findings("integer_clamp")], [2])


class LintSuppressions(TempSourceCase):
    EXPECT = """#![expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "conversions check exactness and target range"
)]
"""

    def test_test_support_allow_is_narrow(self) -> None:
        path = "crates/cadmpeg-test-support/src/lib.rs"
        allowed = "#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]\n"
        self.write(path, allowed)
        self.assertEqual(self.findings("lint_suppression"), [])
        for text in [allowed + allowed, allowed.replace("panic", "unreachable"),
                     allowed.replace("#!", "#")]:
            with self.subTest(text=text):
                self.write(path, text)
                self.assertEqual(len(self.findings("lint_suppression")), 1)

    def test_only_one_exact_serde_erase_macro_expectation_is_exempt(self) -> None:
        path = "crates/cadmpeg-core/src/serde_erase.rs"
        allowed = '#[expect(clippy::disallowed_macros, reason = "single adapter")]\nfn f() {}\n'
        self.write(path, allowed)
        self.assertEqual(self.findings("lint_suppression"), [])
        self.write(path, allowed + allowed)
        self.assertEqual(len(self.findings("lint_suppression")), 1)
        for source in [
            allowed.replace("#[", "#!["),
            allowed.replace("disallowed_macros", "disallowed_methods"),
            allowed.replace("single adapter", ""),
            "mod inner {\n" + allowed + "}\n",
        ]:
            with self.subTest(source=source):
                self.write(path, source)
                self.assertEqual(len(self.findings("lint_suppression")), 1)

    def test_only_the_generated_registry_module_may_expect_dead_code(self) -> None:
        path = "crates/cadmpeg-codec-nx/src/dialect/registry_ids.rs"
        self.write(path, "#![expect(dead_code)]\nconst UNUSED: () = ();\n")
        self.assertEqual(self.findings("lint_suppression"), [])
        for text in ["#[expect(dead_code)]\nconst UNUSED: () = ();\n",
                     "#![expect(unused)]\nconst UNUSED: () = ();\n",
                     "#![expect(dead_code)]\n#![expect(dead_code)]\n"]:
            with self.subTest(text=text):
                self.write(path, text)
                self.assertTrue(self.findings("lint_suppression"))
        self.write(path, "")
        self.write("crates/other/src/dialect/registry_ids.rs", "#![expect(dead_code)]\n")
        self.assertTrue(self.findings("lint_suppression"))

    def test_outer_inner_and_conditional_suppressions_fail(self) -> None:
        self.write("crates/demo/src/lib.rs", """#![allow(dead_code)]
#[expect(clippy::too_many_arguments, reason = "many inputs")]
fn f() {}
#[cfg_attr(feature = "x", allow(unused))]
fn g() {}
""")
        self.assertEqual([f.line for f in self.findings("lint_suppression")], [1, 2, 4])
        for predicate in ['not(test)', 'any(test, feature = "x")']:
            self.write("crates/demo/src/lib.rs",
                       f"#[cfg_attr({predicate}, allow(unused))] fn f() {{}}")
            self.assertEqual(len(self.findings("lint_suppression")), 1)

    def test_only_one_exact_module_conversion_expectation_is_exempt(self) -> None:
        path = "crates/cadmpeg-core/src/convert.rs"
        self.write(path, self.EXPECT + "fn f() {}")
        self.assertEqual(self.findings("lint_suppression"), [])
        self.write(path, self.EXPECT + self.EXPECT + "fn f() {}")
        self.assertEqual(len(self.findings("lint_suppression")), 1)
        for source in [self.EXPECT.replace("#!", "#"),
                       self.EXPECT.replace("clippy::cast_sign_loss,", "dead_code,"),
                       self.EXPECT.replace("conversions check exactness and target range", ""),
                       "mod inner {\n" + self.EXPECT + "fn f() {}\n}"]:
            with self.subTest(source=source):
                self.write(path, source)
                self.assertEqual(len(self.findings("lint_suppression")), 1)
        self.write(path, self.EXPECT + "fn f() {}")
        self.write("crates/demo/src/lib.rs", self.EXPECT)
        self.assertEqual(len(self.findings("lint_suppression")), 1)

    def test_comments_literals_and_test_suppressions_are_exempt(self) -> None:
        self.write("crates/demo/src/lib.rs", """// #[allow(unused)]
fn f() { let s = "#[expect(unused)]"; }
#![cfg_attr(test, allow(clippy::unwrap_used))]
#[cfg_attr(all(feature = "x", test), expect(unused))]
fn g() {}
#[cfg_attr(feature = "x", cfg_attr(test, allow(unused)))]
fn h() {}
#[cfg(test)]
#[allow(dead_code)]
mod tests { #![allow(clippy::unwrap_used)] fn f() {} }
""")
        self.write("crates/demo/src/owner/tests.rs", "#![allow(dead_code)]")
        self.assertEqual(self.findings("lint_suppression"), [])


class NativeByteFields(TempSourceCase):
    def test_rejects_owned_borrowed_fixed_and_nested_payloads(self) -> None:
        self.write("crates/cadmpeg-codec-example/src/native.rs", """
#[derive(Serialize, Deserialize)]
struct Record<'a> {
    owned: Vec<u8>,
    borrowed: &'a [u8],
    fixed: [u8; 4],
    nested: Vec<Option<Vec<u8>>>,
}
#[derive(Serialize)]
enum Value { Bytes(Vec<u8>), Named { bytes: [u8; 2] } }
#[derive(Deserialize)]
struct Tuple(Vec<u8>);
""")
        self.assertEqual(len(self.findings("native_byte_array")), 7)

    def test_a_tagged_reader_derive_is_checked(self) -> None:
        self.write("crates/cadmpeg-codec-example/src/native.rs", """
#[derive(cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind")]
enum Value { Bytes { bytes: Vec<u8> } }
""")
        self.assertEqual(len(self.findings("native_byte_array")), 1)

    def test_manual_serialization_is_checked(self) -> None:
        self.write("crates/cadmpeg-codec-example/src/native.rs", """
struct Manual { bytes: Vec<u8> }
impl serde::Serialize for Manual {}
struct Borrowed<'a>(&'a [u8]);
impl Serialize for Borrowed<'_> {}
struct Safe(NativeBytes<Vec<u8>>);
impl Serialize for Safe {}
""")
        self.assertEqual(len(self.findings("native_byte_array")), 2)

    def test_shared_storage_and_non_wire_storage_are_allowed(self) -> None:
        self.write("crates/cadmpeg-codec-example/src/native.rs", """
#[derive(Serialize, Deserialize)]
struct Record<'a> {
    owned: NativeBytes<Vec<u8>>,
    borrowed: NativeBytes<&'a [u8]>,
    nested: Vec<Option<NativeBytes<Vec<u8>>>>,
    fixed: NativeBytes<[u8; 4]>,
    numbers: Vec<u32>,
    text: String,
}
struct Parser { bytes: Vec<u8> }
#[derive(Serialize, Deserialize)]
#[serde(try_from = "Wire", into = "Wire")]
struct Checked { bytes: Vec<u8> }
#[derive(Serialize, Deserialize)]
struct Wire { bytes: NativeBytes<Vec<u8>> }
#[cfg(test)]
mod tests { #[derive(Serialize)] struct Fixture { bytes: Vec<u8> } }
""")
        self.assertEqual(self.findings("native_byte_array"), [])

    def test_deserialize_mirror_does_not_hide_direct_serialization(self) -> None:
        self.write("crates/cadmpeg-codec-example/src/native.rs", """
#[derive(Serialize, Deserialize)]
#[serde(try_from = "Wire")]
struct Checked { bytes: Vec<u8> }
""")
        self.assertEqual(len(self.findings("native_byte_array")), 1)

    def test_ignores_strings_comments_and_other_crates(self) -> None:
        self.write("crates/cadmpeg-codec-example/src/native.rs", """
// #[derive(Serialize)] struct Comment { bytes: Vec<u8> }
const TEXT: &str = "[u8] Vec<u8>";
#[derive(Serialize)]
struct Record { bytes: NativeBytes<Vec<u8>> }
""")
        self.write("crates/cadmpeg-ir/src/other.rs", """
#[derive(Serialize)]
struct Other { bytes: Vec<u8> }
""")
        self.assertEqual(self.findings("native_byte_array"), [])

    def test_raw_byte_conversion_targets_are_wire_shapes(self) -> None:
        path = self.write("crates/cadmpeg-codec-nx/src/native.rs", '''
#[derive(Serialize, Deserialize)]
#[serde(try_from = "[u8; 2]", into = "[u8; 2]")]
enum Suffix { First, Second }
#[derive(Deserialize)]
#[serde(try_from = "Vec<u8>")]
enum Terminator { First, Second }
#[derive(Serialize, Deserialize)]
#[serde(try_from = "NativeBytes<[u8; 2]>", into = "NativeBytes<[u8; 2]>")]
enum HexSuffix { First, Second }
''')
        findings = policy.scan_native_byte_fields({path: path.read_text()})
        self.assertEqual([item.rule for item in findings], ["native_byte_array"] * 2)
        self.assertIn("Suffix", findings[0].message)
        self.assertIn("Terminator", findings[1].message)

    def test_conversion_attributes_do_not_hide_manual_serde_fields(self) -> None:
        path = self.write("crates/cadmpeg-codec-step/src/native.rs", """
#[derive(Deserialize)]
#[serde(try_from = "Wire", into = "Wire")]
struct Manual { raw: Vec<u8> }
impl Serialize for Manual {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.raw.serialize(s)
    }
}
""")
        findings = policy.scan_native_byte_fields({path: path.read_text()})
        self.assertEqual([item.rule for item in findings], ["native_byte_array"])


class WorkerCountTests(unittest.TestCase):
    def test_jobs_override_sets_the_count(self) -> None:
        with patch.dict(policy.os.environ, {policy.JOBS_ENV: "3"}):
            self.assertEqual(policy.worker_count(), 3)

    def test_invalid_jobs_override_fails(self) -> None:
        for value in ("0", "-2", "four"):
            with self.subTest(value=value), patch.dict(policy.os.environ, {policy.JOBS_ENV: value}):
                with self.assertRaises(SystemExit):
                    policy.worker_count()

    def test_allowed_cpus_set_the_count_without_override(self) -> None:
        with patch.dict(policy.os.environ, {policy.JOBS_ENV: ""}), \
                patch.object(policy.os, "process_cpu_count", return_value=2, create=True), \
                patch.object(policy.os, "cpu_count", return_value=64):
            self.assertEqual(policy.worker_count(), 2)

    def test_affinity_sets_the_count_before_python_3_13(self) -> None:
        with patch.dict(policy.os.environ, {policy.JOBS_ENV: ""}), \
                patch.object(policy.os, "process_cpu_count", None, create=True), \
                patch.object(policy.os, "sched_getaffinity", return_value={0, 1, 2, 3}, create=True), \
                patch.object(policy.os, "cpu_count", return_value=64):
            self.assertEqual(policy.worker_count(), 4)

    def test_cpu_count_is_the_last_fallback(self) -> None:
        with patch.dict(policy.os.environ, {policy.JOBS_ENV: ""}), \
                patch.object(policy.os, "process_cpu_count", None, create=True), \
                patch.object(policy.os, "sched_getaffinity", None, create=True), \
                patch.object(policy.os, "cpu_count", return_value=None):
            self.assertEqual(policy.worker_count(), 1)


class JsonSecondDeserializerTests(TempSourceCase):
    def test_value_and_slice_reads_fail_in_production_and_tests(self) -> None:
        self.write("crates/cadmpeg-ir/src/read.rs",
                   "fn f(v: Value) { let _: T = serde_json::from_value(v).unwrap(); }\n"
                   "#[cfg(test)]\nmod tests {\n    use serde_json::{from_slice, Value};\n}\n")
        self.write("crates/cadmpeg-codec-f3d/src/json.rs",
                   "fn f(b: &[u8]) { serde_json::Deserializer::from_slice(b); }\n"
                   "use serde_json::value::{from_value, Value as V};\n")
        findings = self.findings("json_second_deserializer")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-codec-f3d/src/json.rs", 1),
                          ("crates/cadmpeg-codec-f3d/src/json.rs", 2),
                          ("crates/cadmpeg-ir/src/read.rs", 1),
                          ("crates/cadmpeg-ir/src/read.rs", 4)])

    def test_a_hub_wire_type_reads_only_from_its_deserializer(self) -> None:
        self.write("crates/cadmpeg-test-support/src/sweep.rs",
                   "fn f(v: &Value) { CadIr::deserialize(v); }\n"
                   "fn g<D>(deserializer: D) { CadIr::deserialize(deserializer); }\n")
        findings = self.findings("json_second_deserializer")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-test-support/src/sweep.rs", 1)])

    def test_text_reads_comments_and_exempt_files_pass(self) -> None:
        self.write("crates/cadmpeg-ir/src/read.rs",
                   "// serde_json::from_value reads a Value.\n"
                   "fn f(t: &str) { serde_json::from_str::<T>(t); }\n")
        self.write("crates/cadmpeg-core/src/tagged/tests.rs",
                   "fn f(v: Value) { serde_json::from_value::<T>(v); }\n")
        self.assertEqual(self.findings("json_second_deserializer"), [])


class JsonSecondSerializerTests(TempSourceCase):
    def test_value_writes_through_serde_json_fail(self) -> None:
        self.write("crates/cadmpeg-ir/src/write.rs",
                   "fn f(t: &T) { serde_json::to_value(t); }\n"
                   "#[cfg(test)]\nmod tests {\n    use serde_json::{to_value, Value};\n"
                   "    use serde_json::value::to_value as tv;\n"
                   "    use serde_json::value::{self, to_value as tv2};\n}\n")
        findings = self.findings("json_second_serializer")
        self.assertEqual([(item.path, item.line) for item in findings],
                         [("crates/cadmpeg-ir/src/write.rs", 1),
                          ("crates/cadmpeg-ir/src/write.rs", 4),
                          ("crates/cadmpeg-ir/src/write.rs", 5),
                          ("crates/cadmpeg-ir/src/write.rs", 6)])

    def test_core_writers_comments_and_the_derive_crate_pass(self) -> None:
        self.write("crates/cadmpeg-ir/src/write.rs",
                   "// serde_json::to_value writes through Value.\n"
                   "use cadmpeg_core::json;\nuse serde_json::Value;\n"
                   "fn f(t: &T) { cadmpeg_core::serde_erase::json::to_value(t); json!(1); }\n")
        self.write("crates/cadmpeg-derive/tests/name.rs",
                   "use serde_json::json;\nfn f() { serde_json::to_value(1); }\n")
        self.assertEqual(self.findings("json_second_serializer"), [])


class RecordLiteralTest(unittest.TestCase):
    FULL = """fn f() -> Vertex {
    Vertex {
        id,
        point,
        tolerance: None,
    }
}
"""

    def scan(self, source: str) -> list:
        path = policy.ROOT / "crates/cadmpeg-codec-step/src/example.rs"
        return policy.scan_record_literals({path: source})

    def test_a_literal_that_names_every_field_fails(self) -> None:
        (finding,) = self.scan(self.FULL)
        self.assertEqual((finding.rule, finding.line), ("record_literals", 2))
        self.assertIn("names every field of Vertex", finding.message)

    def test_a_literal_over_its_constructor_passes(self) -> None:
        source = "fn f() -> Vertex { Vertex { tolerance, ..Vertex::new(id, point) } }"
        self.assertEqual(self.scan(source), [])

    def test_a_literal_that_carries_every_field_over_passes(self) -> None:
        source = ("fn f(&self) -> Vertex { Vertex { id: self.id.clone(), point: self.point.clone(), "
                  "tolerance: self.tolerance.map(|held| held.get()) } }")
        self.assertEqual(self.scan(source), [])
        self.assertEqual(len(self.scan(source.replace("self.point", "other.point"))), 1)


class ArithmeticBoundariesTests(TempSourceCase):
    def write_workspace(self, crates: tuple[str, ...] = ("cadmpeg-core", "cadmpeg-test-support")) -> None:
        members = ", ".join(f'"crates/{crate}"' for crate in crates)
        self.write("Cargo.toml", f'[workspace]\nmembers = [{members}]\n')
        for crate in crates:
            self.write(f"crates/{crate}/Cargo.toml", f'[package]\nname = "{crate}"\n')

    def test_valid_manifest_and_attribute_forms_pass(self) -> None:
        self.write_workspace(("cadmpeg-a", "cadmpeg-b", "cadmpeg-test-support"))
        self.write("crates/cadmpeg-a/src/deny.rs", "#![deny(clippy::arithmetic_side_effects)]\n")
        self.write("crates/cadmpeg-a/src/warn.rs", "#![warn(clippy::indexing_slicing, clippy::arithmetic_side_effects)]\n")
        self.write("crates/cadmpeg-a/src/cfg.rs",
                   "// doc\n#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]\n")
        self.write("crates/cadmpeg-b/src/lib.rs", "pub fn ok() {}\n")
        self.write(
            "docs/arithmetic-boundaries.toml",
            'require_all_crates = true\n\n'
            '[cadmpeg-a]\nmodules = ["src/cfg.rs", "src/deny.rs", "src/warn.rs"]\n\n'
            '[cadmpeg-b]\nexempt = "no untrusted integer math"\n',
        )
        self.assertEqual(self.findings("arithmetic_boundaries"), [])
        self.assertEqual(self.findings("lint_suppression"), [])

    def test_rejects_bad_schema_stale_unsorted_duplicate_and_unknown_entries(self) -> None:
        self.write_workspace(("cadmpeg-a", "cadmpeg-b", "cadmpeg-test-support"))
        self.write("crates/cadmpeg-a/src/one.rs", "#![deny(clippy::arithmetic_side_effects)]\n")
        self.write("crates/cadmpeg-a/src/two.rs", "#![deny(clippy::arithmetic_side_effects)]\n")
        self.write(
            "docs/arithmetic-boundaries.toml",
            'require_all_crates = "yes"\n\n'
            '[cadmpeg-a]\n'
            'modules = ["src/two.rs", "src/one.rs", "src/one.rs", "src/missing.rs", "../escape.rs"]\n\n'
            '[cadmpeg-missing]\nexempt = "unknown"\n',
        )
        messages = [item.message for item in self.findings("arithmetic_boundaries")]
        self.assertTrue(any("boolean" in msg for msg in messages), messages)
        self.assertTrue(any("must be sorted" in msg for msg in messages), messages)
        self.assertTrue(any("duplicate" in msg for msg in messages), messages)
        self.assertTrue(any("Stale entry" in msg for msg in messages), messages)
        self.assertTrue(any("normalized crate-relative" in msg for msg in messages), messages)
        self.assertTrue(any("not a workspace member" in msg for msg in messages), messages)

    def test_rejects_both_empty_and_unsorted_crate_tables(self) -> None:
        self.write_workspace(("cadmpeg-a", "cadmpeg-b", "cadmpeg-c"))
        self.write("crates/cadmpeg-a/src/lib.rs", "#![deny(clippy::arithmetic_side_effects)]\n")
        self.write(
            "docs/arithmetic-boundaries.toml",
            'require_all_crates = false\n\n'
            '[cadmpeg-b]\nmodules = ["src/lib.rs"]\nexempt = "both"\n\n'
            '[cadmpeg-a]\nmodules = []\n\n'
            '[cadmpeg-c]\nexempt = "   "\n',
        )
        messages = [item.message for item in self.findings("arithmetic_boundaries")]
        self.assertTrue(any("must be sorted" in msg for msg in messages), messages)
        self.assertTrue(any("exactly one of" in msg for msg in messages), messages)
        self.assertTrue(any("non-empty list" in msg for msg in messages), messages)
        self.assertTrue(any("non-empty string reason" in msg for msg in messages), messages)

    def test_require_all_crates_enforces_production_members_only(self) -> None:
        self.write_workspace(("cadmpeg-a", "cadmpeg-b", "cadmpeg-test-support"))
        self.write("crates/cadmpeg-a/src/lib.rs", "#![deny(clippy::arithmetic_side_effects)]\n")
        self.write(
            "docs/arithmetic-boundaries.toml",
            'require_all_crates = true\n\n[cadmpeg-a]\nmodules = ["src/lib.rs"]\n',
        )
        findings = self.findings("arithmetic_boundaries")
        self.assertEqual(len(findings), 1)
        self.assertIn("cadmpeg-b", findings[0].message)

    def test_module_must_enable_lint_in_production_at_top_level(self) -> None:
        self.write_workspace(("cadmpeg-a",))
        cases = {
            "src/missing.rs": "pub fn f() {}\n",
            "src/outer.rs": "#[deny(clippy::arithmetic_side_effects)]\npub fn f() {}\n",
            "src/gated_only.rs": "#![cfg_attr(test, deny(clippy::arithmetic_side_effects))]\n",
            "src/nested.rs": "mod inner { #![deny(clippy::arithmetic_side_effects)] }\n",
            "src/inner_cfg_mod.rs": "#[cfg(test)] mod tests { #![deny(clippy::arithmetic_side_effects)] }\n",
            "src/after_item.rs": "pub fn f() {}\n#![deny(clippy::arithmetic_side_effects)]\n",
        }
        for rel, body in cases.items():
            self.write(f"crates/cadmpeg-a/{rel}", body)
        self.write("crates/cadmpeg-a/src/test_helper.rs", "#![deny(clippy::arithmetic_side_effects)]\n")
        listed = ", ".join(f'"{rel}"' for rel in sorted([*cases, "src/test_helper.rs"]))
        self.write(
            "docs/arithmetic-boundaries.toml",
            f'require_all_crates = false\n\n[cadmpeg-a]\nmodules = [{listed}]\n',
        )
        findings = self.findings("arithmetic_boundaries")
        self.assertEqual(
            {item.path for item in findings},
            {*(f"crates/cadmpeg-a/{rel}" for rel in cases), "docs/arithmetic-boundaries.toml"},
        )


class UncheckedIntegerMethodTests(TempSourceCase):
    def configure(self, code: str, *, listed: bool = True) -> None:
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/cadmpeg-a"]\n')
        self.write("crates/cadmpeg-a/Cargo.toml", '[package]\nname = "cadmpeg-a"\n')
        self.write(
            "crates/cadmpeg-a/src/lib.rs",
            "#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]\n" + code,
        )
        modules = '["src/lib.rs"]' if listed else None
        if modules is not None:
            self.write(
                "docs/arithmetic-boundaries.toml",
                f'require_all_crates = false\n\n[cadmpeg-a]\nmodules = {modules}\n',
            )

    def test_rejects_panicking_calls_in_enforced_module(self) -> None:
        self.configure("""fn f(x: u64, y: i64, d: u64) {
    let _ = x.pow(3);
    let _ = x.next_power_of_two();
    let _ = x.next_multiple_of(d);
    let _ = x.next_multiple_of(0);
    let _ = x.next_multiple_of(8);
    let _ = x.next_multiple_of(PAGE_SIZE);
    let _ = y.div_euclid(0);
    let _ = y.div_euclid(-1);
    let _ = y.div_euclid((-1));
    let _ = x.div_euclid(d);
    let _ = (a_flag(0.0_f64), x.div_euclid(d));
    let _ = y.rem_euclid(0);
    let _ = y.rem_euclid(-1);
    let _ = x.rem_euclid(d);
    let _ = x.div_ceil(0);
    let _ = x.div_ceil(d);
    let _ = x.div_ceil(STRIDE);
}
""")
        self.assertEqual([f.line for f in self.findings("unchecked_integer_method")], list(range(3, 20)))

    def test_allows_safe_literals_float_div_euclid_and_masked_regions(self) -> None:
        self.configure("""fn f(x: u64, y: i64, a: f64, b: f64) {
    let _ = x.checked_pow(3);
    let _ = x.checked_next_power_of_two();
    let _ = x.checked_next_multiple_of(8);
    let _ = x.div_ceil(32);
    let _ = x.div_ceil(146_097);
    let _ = x.div_ceil(0x10_usize);
    let _ = y.div_euclid(2);
    let _ = y.div_euclid(4);
    let _ = y.div_euclid(146_097);
    let _ = a.div_euclid(2.0);
    let _ = a.div_euclid(TAU);
    let _ = a.div_euclid(PI);
    let _ = a.div_euclid(std::f64::consts::TAU);
    let _ = (a as f64).div_euclid(b);
    let _ = y.rem_euclid(4);
    let _ = a.rem_euclid(TAU);
    let _ = (a as f64).rem_euclid(b);
    let _ = 2.0_f64.rem_euclid(b);
    let _ = a.powf(2.0);
    let _ = a.powi(2);
    // x.pow(3)
    let _ = "x.next_power_of_two()";
}
#[cfg(test)]
mod tests {
    fn t(x: u64, d: u64) {
        let _ = x.pow(3);
        let _ = x.div_ceil(d);
    }
}
""")
        self.assertEqual(self.findings("unchecked_integer_method"), [])

    def test_ignores_unlisted_modules(self) -> None:
        self.configure("fn f(x: u64) { let _ = x.pow(3); }\n", listed=False)
        self.assertEqual(self.findings("unchecked_integer_method"), [])


class AllocationBoundariesTests(TempSourceCase):
    def write_workspace(self, crates: tuple[str, ...] = ("cadmpeg-a", "cadmpeg-b", "cadmpeg-test-support")) -> None:
        members = ", ".join(f'"crates/{crate}"' for crate in crates)
        self.write("Cargo.toml", f'[workspace]\nmembers = [{members}]\n')
        for crate in crates:
            self.write(f"crates/{crate}/Cargo.toml", f'[package]\nname = "{crate}"\n')

    def test_valid_manifest_and_attribute_forms_pass(self) -> None:
        self.write_workspace()
        self.write("crates/cadmpeg-a/src/deny.rs", "#![deny(clippy::disallowed_methods)]\n")
        self.write("crates/cadmpeg-a/src/warn.rs", "#![warn(clippy::indexing_slicing, clippy::disallowed_methods)]\n")
        self.write("crates/cadmpeg-a/src/cfg.rs",
                   "// doc\n#![cfg_attr(not(test), deny(clippy::disallowed_methods))]\n")
        self.write("crates/cadmpeg-b/src/lib.rs", "pub fn ok() {}\n")
        self.write(
            "docs/allocation-boundaries.toml",
            'require_all_crates = true\n\n'
            '[cadmpeg-a]\nmodules = ["src/cfg.rs", "src/deny.rs", "src/warn.rs"]\n\n'
            '[cadmpeg-b]\nexempt = "not yet migrated to clippy::disallowed_methods"\n',
        )
        self.assertEqual(self.findings("allocation_boundaries"), [])
        self.assertEqual(self.findings("lint_suppression"), [])

    def test_rejects_bad_manifest_and_missing_or_misplaced_attrs(self) -> None:
        self.write_workspace(("cadmpeg-a", "cadmpeg-b"))
        cases = {
            "src/missing.rs": "pub fn f() {}\n",
            "src/outer.rs": "#[deny(clippy::disallowed_methods)]\npub fn f() {}\n",
            "src/gated_only.rs": "#![cfg_attr(test, deny(clippy::disallowed_methods))]\n",
            "src/nested.rs": "mod inner { #![deny(clippy::disallowed_methods)] }\n",
            "src/after_item.rs": "pub fn f() {}\n#![deny(clippy::disallowed_methods)]\n",
        }
        for rel, body in cases.items():
            self.write(f"crates/cadmpeg-a/{rel}", body)
        listed = ", ".join(f'"{rel}"' for rel in sorted(cases))
        self.write(
            "docs/allocation-boundaries.toml",
            f'require_all_crates = true\n\n[cadmpeg-a]\nmodules = [{listed}, "src/missing.rs"]\n',
        )
        findings = self.findings("allocation_boundaries")
        self.assertEqual(
            {item.path for item in findings},
            {*(f"crates/cadmpeg-a/{rel}" for rel in cases), "docs/allocation-boundaries.toml"},
        )
        messages = [item.message for item in findings if item.path == "docs/allocation-boundaries.toml"]
        self.assertTrue(any("duplicate" in msg for msg in messages), messages)
        self.assertTrue(any("cadmpeg-b" in msg for msg in messages), messages)


class IndexingBoundariesTests(TempSourceCase):
    def write_workspace(self, crates: tuple[str, ...] = ("cadmpeg-a", "cadmpeg-b", "cadmpeg-test-support")) -> None:
        members = ", ".join(f'"crates/{crate}"' for crate in crates)
        self.write("Cargo.toml", f'[workspace]\nmembers = [{members}]\n')
        for crate in crates:
            self.write(f"crates/{crate}/Cargo.toml", f'[package]\nname = "{crate}"\n')

    def test_valid_manifest_and_attribute_forms_pass(self) -> None:
        self.write_workspace()
        self.write("crates/cadmpeg-a/src/deny.rs", "#![deny(clippy::indexing_slicing)]\n")
        self.write("crates/cadmpeg-a/src/warn.rs", "#![warn(clippy::indexing_slicing, clippy::arithmetic_side_effects)]\n")
        self.write("crates/cadmpeg-a/src/cfg.rs",
                   "// doc\n#![cfg_attr(not(test), deny(clippy::indexing_slicing))]\n")
        self.write("crates/cadmpeg-b/src/lib.rs", "pub fn ok() {}\n")
        self.write(
            "docs/indexing-boundaries.toml",
            'require_all_crates = true\n\n'
            '[cadmpeg-a]\nmodules = ["src/cfg.rs", "src/deny.rs", "src/warn.rs"]\n\n'
            '[cadmpeg-b]\nexempt = "not yet migrated to clippy::indexing_slicing"\n',
        )
        self.assertEqual(self.findings("indexing_boundaries"), [])
        self.assertEqual(self.findings("lint_suppression"), [])

    def test_rejects_bad_manifest_and_missing_or_misplaced_attrs(self) -> None:
        self.write_workspace(("cadmpeg-a", "cadmpeg-b"))
        cases = {
            "src/missing.rs": "pub fn f() {}\n",
            "src/outer.rs": "#[warn(clippy::indexing_slicing)]\npub fn f() {}\n",
            "src/gated_only.rs": "#![cfg_attr(test, warn(clippy::indexing_slicing))]\n",
            "src/after_item.rs": "pub fn f() {}\n#![warn(clippy::indexing_slicing)]\n",
        }
        for rel, body in cases.items():
            self.write(f"crates/cadmpeg-a/{rel}", body)
        listed = ", ".join(f'"{rel}"' for rel in sorted(cases))
        self.write(
            "docs/indexing-boundaries.toml",
            f'require_all_crates = true\n\n[cadmpeg-a]\nmodules = [{listed}, "src/stale.rs"]\n',
        )
        findings = self.findings("indexing_boundaries")
        self.assertEqual(
            {item.path for item in findings},
            {*(f"crates/cadmpeg-a/{rel}" for rel in cases), "docs/indexing-boundaries.toml"},
        )
        messages = [item.message for item in findings if item.path == "docs/indexing-boundaries.toml"]
        self.assertTrue(any("Stale entry" in msg for msg in messages), messages)
        self.assertTrue(any("cadmpeg-b" in msg for msg in messages), messages)


if __name__ == "__main__":
    unittest.main()
