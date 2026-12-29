#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Compile the cadmpeg schemas and check the examples against them.

Needs an OpenUSD installation with usdGenSchema on PATH and the pxr module.
Pass the schema.usda of the preliminary UsdSolid proposal, so that the
PrelimBrep properties are known: check.py PATH/TO/UsdSolid/schema.usda
"""

import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
OPEN_NAMESPACES = ("cadmpeg:op:", "cadmpeg:brepConstruction:")


def compile_schema(source, out):
    out.mkdir(parents=True)
    done = subprocess.run(
        ["usdGenSchema", source.name, str(out)],
        cwd=source.parent,
        capture_output=True,
        text=True,
    )
    if done.returncode or not (out / "generatedSchema.usda").exists():
        sys.exit(f"{source}: {done.stdout}{done.stderr}")
    info = out / "plugInfo.json"
    text = info.read_text()
    for name, value in (
        ("@PLUG_INFO_ROOT@", "."),
        ("@PLUG_INFO_RESOURCE_PATH@", "."),
        ("@PLUG_INFO_LIBRARY_PATH@", ""),
    ):
        text = text.replace(name, value)
    info.write_text(text)


def codeless_copy(source, folder):
    """Copy a schema and make it a codeless library with a local path."""
    from pxr import Sdf

    folder.mkdir(parents=True)
    layer = Sdf.Layer.FindOrOpen(str(source))
    target = folder / "schema.usda"
    layer.Export(str(target))
    copy = Sdf.Layer.FindOrOpen(str(target))
    data = dict(copy.GetPrimAtPath("/GLOBAL").customData)
    data.update(libraryPath=".", skipCodeGeneration=True)
    copy.GetPrimAtPath("/GLOBAL").customData = data
    copy.Save()
    return target


def total(values):
    return sum(values or [])


class Check:
    def __init__(self, stage, label):
        self.stage, self.label, self.errors = stage, label, []

    def fail(self, prim, text):
        self.errors.append(f"{self.label}{prim.GetPath()}: {text}")

    def run(self):
        for prim in self.stage.TraverseAll():
            self.schemas(prim)
            self.properties(prim)
            self.parallel(prim)
        return self.errors

    def schemas(self, prim):
        from pxr import Usd

        registry = Usd.SchemaRegistry()
        name = prim.GetTypeName()
        if name and not registry.FindConcretePrimDefinition(name):
            self.fail(prim, f"unknown type {name}")
        known = set(prim.GetPrimDefinition().GetAppliedAPISchemas())
        for api in prim.GetPrimTypeInfo().GetAppliedAPISchemas():
            if api not in known:
                self.fail(prim, f"unknown API schema {api}")

    def properties(self, prim):
        names = set(prim.GetPrimDefinition().GetPropertyNames())
        for prop in prim.GetAuthoredProperties():
            name = prop.GetName()
            attribute = name.startswith("cadmpeg:attribute:")
            if name not in names and not (
                name.startswith(OPEN_NAMESPACES)
                or (attribute and name.endswith(":value"))
            ):
                self.fail(prim, f"{name} is not in a schema")
            rel = prim.GetRelationship(name)
            if rel:
                for path in rel.GetTargets():
                    if not self.stage.GetObjectAtPath(path):
                        self.fail(prim, f"{name} has no target {path}")
                continue
            attr = prim.GetAttribute(name)
            allowed = attr.GetMetadata("allowedTokens")
            if name in names and allowed and attr.HasValue():
                value = attr.Get()
                values = [value] if isinstance(value, str) else value
                for bad in {v for v in values if v not in allowed}:
                    self.fail(prim, f"{name} has the unknown token {bad!r}")
            for path in attr.GetConnections():
                source = self.stage.GetAttributeAtPath(path)
                if not source or not source.HasValue():
                    self.fail(prim, f"{name} has no connected value {path}")
                elif not self.agrees(prim, attr, source):
                    self.fail(prim, f"{name} differs from {path}")

    def agrees(self, prim, attr, source):
        negated = prim.GetAttribute("cadmpeg:binding:negated").Get() or []
        sign = -1 if attr.GetName() in negated else 1
        have, want = attr.Get(), source.Get()
        if isinstance(want, float):
            return abs(have - sign * want) <= 1e-6 * max(1, abs(want))
        return have == want

    def parallel(self, prim):
        def get(name):
            return prim.GetAttribute(name).Get()

        def same(count, *names):
            for name in names:
                value = get(name)
                if value is not None and len(value) != count:
                    self.fail(prim, f"{name} has {len(value)} of {count}")

        if prim.GetTypeName() == "CadmpegSketch":
            p = "cadmpeg:sketch:"
            ids = get(p + "entityIds") or []
            same(
                len(ids),
                *(p + n for n in ("entityTypes", "entityNames")),
                *(p + n for n in ("entityPointCounts", "entityScalarCounts")),
            )
            same(total(get(p + "entityPointCounts")), p + "entityPoints")
            same(total(get(p + "entityScalarCounts")), p + "entityScalars")
            same(
                len(get(p + "constraintIds") or []),
                *(p + n for n in ("constraintTypes", "constraintValues")),
                *(
                    p + n
                    for n in ("constraintOperandCounts", "constraintParameters")
                ),
            )
            same(
                total(get(p + "constraintOperandCounts")),
                *(p + n for n in ("operandEntities", "operandRoles")),
                *(p + n for n in ("operandRoleIndices", "operandSelections")),
            )
            for entity in get(p + "operandEntities") or []:
                if entity >= 0 and entity not in ids:
                    self.fail(prim, f"operand names no entity {entity}")
        if prim.GetTypeName() == "CadmpegTopologyNames":
            p = "cadmpeg:topologyNames:"
            count = len(get(p + "nodeTypes") or [])
            node = ("Features", "Roles", "Sketches", "Entities", "Ordinals")
            same(count, *(p + "node" + n for n in node))
            same(count, p + "elementTypes", p + "childCounts", p + "nativeNames")
            same(total(get(p + "childCounts")), p + "children")
        if prim.GetTypeName() == "PrelimBrep":
            p = "cadmpeg:brepElement:"
            for element, base in (
                ("face", "face:loopCount"),
                ("edge", "edge:curveType"),
                ("vertex", "vertex:pointType"),
            ):
                same(
                    len(get(base) or []),
                    *(
                        p + element + n
                        for n in ("Ids", "Names", "Tolerances", "NameNodes")
                    ),
                )
        for api in prim.GetAppliedSchemas():
            kind, _, instance = api.partition(":")
            if kind == "CadmpegSelectionAPI":
                p = f"cadmpeg:selection:{instance}:"
                same(
                    len(get(p + "pickTypes") or []),
                    *(p + n for n in ("pickTargets", "pickElements")),
                    *(p + n for n in ("pickNameNodes", "pickPrincipals")),
                    *(p + n for n in ("pickOccurrences", "witnessPoints")),
                    *(p + n for n in ("witnessDirections", "resolutions")),
                )
            if kind == "CadmpegBrepExactCarrierAPI":
                p = f"cadmpeg:brepExactCarrier:{instance}:"
                same(
                    len(get(p + "elementIndices") or []),
                    *(p + n for n in ("origin", "axis", "refDirection")),
                    *(p + n for n in ("radius", "secondaryRadius", "semiAngle")),
                )


def variant_stages(path):
    from pxr import Usd

    stage = Usd.Stage.Open(str(path))
    yield stage, path.name
    sets = stage.GetDefaultPrim().GetVariantSets()
    for name in sets.GetNames():
        for variant in sets.GetVariantSet(name).GetVariantNames():
            sets.GetVariantSet(name).SetVariantSelection(variant)
            yield stage, f"{path.name}[{name}={variant}]"


def main():
    from pxr import Plug

    if len(sys.argv) != 2:
        sys.exit(__doc__)
    with tempfile.TemporaryDirectory() as temp:
        temp = pathlib.Path(temp)
        solid = codeless_copy(pathlib.Path(sys.argv[1]), temp / "src")
        for source in [solid, *sorted(HERE.glob("*/schema.usda"))]:
            out = temp / "plugins" / source.parent.name
            compile_schema(source, out)
            Plug.Registry().RegisterPlugins(str(out))
        errors, count = [], 0
        for path in sorted((HERE / "examples").glob("*.usda")):
            for stage, label in variant_stages(path):
                errors += Check(stage, label).run()
                count += 1
    print("\n".join(errors) or f"{count} stages pass")
    return bool(errors)


if __name__ == "__main__":
    sys.exit(main())
