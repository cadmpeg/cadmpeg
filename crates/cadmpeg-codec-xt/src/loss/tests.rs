// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the transmit-file loss vocabulary.

use std::collections::BTreeSet;

use super::XtLossCode;

#[test]
fn code_strings_are_pinned() {
    let codes: Vec<&str> = XtLossCode::ALL.iter().map(|code| code.code()).collect();
    assert_eq!(
        codes,
        [
            "header.format-undeclared",
            "header.metadata-noncanonical",
            "geometry.framed-without-carriers",
            "geometry.family-not-transferred",
            "geometry.carrier-not-transferred",
            "geometry.carrier-assumed",
            "geometry.pcurve-not-transferred",
            "geometry.completion-budget-exhausted",
            "geometry.pcurve-completion-unresolved",
            "topology.not-transferred",
            "topology.faces-not-emitted",
            "topology.fin-pcurve-incidence-assumed",
            "topology.fin-pcurve-rejected",
            "topology.edge-interval-reanchored",
            "topology.edge-interval-off-chart",
            "topology.edge-interval-dropped",
            "kernel.schema-base-unestablished",
            "kernel.schema-fields-assumed",
            "source.kernel-dialect-unverified",
            "source.dialect-layer-collision",
            "source.text-stream-stopped",
            "source.bare-stream-unframed",
            "kernel.text-reading-assumed",
            "metadata.attribute-unresolved",
            "assembly.instance-unplaced",
            "assembly.placement-assumed",
            "assembly.root-part-assumed",
            "assembly.root-placement-assumed",
            "assembly.part-bodies-assumed",
            "body.resolution-invalid",
            "body.resolution-unread",
            "writer.procedural-reduced-to-carrier",
            "writer.unreferenced-carrier-omitted",
            "writer.pcurve-omitted",
            "writer.occurrence-omitted",
            "writer.occurrence-assumed",
            "writer.prototype-reference-omitted",
            "writer.names-omitted",
            "writer.product-definition-omitted",
            "writer.blend-radius-sign-restated",
            "writer.body-omitted",
            "writer.degenerate-curve-omitted",
            "writer.edge-interval-dropped",
            "writer.tessellation-omitted",
            "writer.mesh-detail-omitted",
            "writer.body-kind-restated",
            "writer.open-mesh-assumed",
            "writer.polyline-parameter-assumed",
            "writer.pcurve-ends-unreached",
            "writer.sweep-vector-restated",
            "writer.offset-extension-restated",
            "writer.face-omitted",
            "writer.edge-curve-omitted",
            "writer.pcurve-fitted",
            "writer.edge-interval-from-vertices",
        ]
    );
}

#[test]
fn codes_are_unique_and_well_formed() {
    let mut seen = BTreeSet::new();
    for code in XtLossCode::ALL {
        let text = code.code();
        assert!(seen.insert(text), "duplicate code {text}");
        let (family, detail) = text.split_once('.').expect("family.detail shape");
        assert!(!family.is_empty() && !detail.is_empty());
        assert!(
            text.bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'.' || byte == b'-'),
            "code {text} is not lowercase kebab"
        );
    }
}

#[test]
fn note_takes_severity_from_the_code() {
    for code in XtLossCode::ALL {
        let note = code.note("x");
        assert_eq!(note.severity, code.severity());
        assert_eq!(note.message, "x");
    }
}
