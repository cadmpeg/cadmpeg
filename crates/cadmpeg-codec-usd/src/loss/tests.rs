// SPDX-License-Identifier: Apache-2.0

use super::UsdLossCode;

/// Value-level golden: the stable string form of every code, pinned.
#[test]
fn code_strings_are_pinned() {
    let codes: Vec<&str> = UsdLossCode::ALL.iter().map(|code| code.code()).collect();
    assert_eq!(
        codes,
        [
            "source.dialect-unverified",
            "container.directory-recovered",
            "metadata.header-controls-omitted",
            "composition.sublayers-not-composed",
            "composition.external-arc",
            "composition.layer-unavailable",
            "composition.target-missing",
            "composition.target-unresolved",
            "composition.variant-not-selected",
            "composition.over-undefined",
            "composition.cycle",
            "composition.override-not-applied",
            "prim.type-not-transferred",
            "prim.intrinsic-not-transferred",
            "prim.api-schema-not-transferred",
            "attribute.property-not-transferred",
            "attribute.value-malformed",
            "attribute.animation-not-transferred",
            "metadata.not-transferred",
            "crate.value-not-read",
            "xform.malformed",
            "xform.not-transferred",
            "mesh.subdivision-not-applied",
            "mesh.face-rejected",
            "mesh.face-cut-approximated",
            "mesh.primvar-not-transferred",
            "mesh.normals-not-transferred",
            "mesh.subset-not-transferred",
            "curves.rejected",
            "curves.not-transferred",
            "nurbs.trim-not-transferred",
            "nurbs.trim-region-assumed",
            "nurbs.boundary-not-transferred",
            "nurbs.range-not-transferred",
            "appearance.display-color-not-transferred",
            "appearance.material-not-transferred",
            "appearance.texture-mapping-approximated",
            "appearance.texture-unlocated",
            "brep.element-not-transferred",
            "brep.subset-not-transferred",
            "topology.face-boundary-unstated",
            "physics.joint-property-not-transferred",
            "physics.solver-property-not-transferred",
            "physics.property-not-transferred",
            "export.vertex-precision",
            "export.face-not-written",
            "export.mesh-coarse",
            "export.curve-not-written",
            "export.curve-range-not-written",
            "export.channel-not-written",
            "export.display-mesh-not-written",
            "export.mesh-role-unresolved",
            "export.appearance-reduced",
            "export.texture-external",
            "export.topology-tessellated",
            "export.brep-not-written",
            "export.brep-untrimmed",
            "export.brep-pole-not-written",
            "export.carrier-not-written",
            "export.joint-not-written",
            "export.solver-property-not-written",
            "export.design-not-written",
            "export.bom-exclusion-not-written",
            "export.physics-not-written",
            "export.group-face-not-written",
            "export.occurrence-state-not-written",
            "export.reference-not-written",
            "export.edge-range-assumed",
            "export.vertex-tolerance-widened",
        ]
    );
}

/// Codes are unique and use the stable `family.detail` kebab shape.
#[test]
fn codes_are_unique_and_well_formed() {
    cadmpeg_test_support::losses::assert_codes_well_formed(
        UsdLossCode::ALL.iter().map(|code| code.code()),
        u8::is_ascii_lowercase,
    );
}

/// The note builder fixes severity from the code.
#[test]
fn note_takes_severity_from_the_code() {
    for code in UsdLossCode::ALL {
        let note = code.note("x");
        assert_eq!(note.severity, code.spec().1);
        assert_eq!(note.message, "x");
        assert_eq!(note.code, code.kind());
    }
}

/// The floored codes are the list of `usd.md` §18.
#[test]
fn strict_floors_are_the_listed_codes() {
    use cadmpeg_ir::report::Severity;
    let floored: Vec<_> = UsdLossCode::ALL
        .iter()
        .filter_map(|code| code.kind().strict_floor().map(|floor| (code.code(), floor)))
        .collect();
    assert_eq!(
        floored,
        [
            ("container.directory-recovered", Severity::Warning),
            ("composition.target-missing", Severity::Warning),
            ("attribute.value-malformed", Severity::Warning),
            ("xform.malformed", Severity::Warning),
            ("mesh.face-rejected", Severity::Warning),
            ("curves.rejected", Severity::Warning),
            ("nurbs.range-not-transferred", Severity::Warning),
        ]
    );
}
