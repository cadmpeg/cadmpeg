// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of every authored fixture.

use crate::test_support::brep_text::CYLINDER;
use crate::test_support::corpus_fixtures;
use crate::test_support::test_archive::decode_entries;

use super::*;
use cadmpeg_ir::report::check::Check;

#[test]
fn every_fixture_states_at_most_one_scope_that_passes_the_design_rules() {
    let paths = corpus_fixtures();
    assert!(paths
        .iter()
        .any(|path| path.ends_with("design_history.FCStd")));
    for path in paths {
        let bytes = std::fs::read(&path).expect("fixture bytes");
        let decoded = crate::test_support::cached_full_decode(&bytes).expect("decode fixture");
        let ir = decoded.ir();
        assert!(ir.design.scopes.len() <= 1, "{}", path.display());
        let findings = cadmpeg_ir::validate_neutral(ir)
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| finding.check == Check::Design)
            .collect::<Vec<_>>();
        assert!(findings.is_empty(), "{}: {findings:#?}", path.display());
    }
}

#[test]
fn python_body_member_resolves_tip_and_unresolved_tip_keeps_body() {
    use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::refs::{Member, Position};

    for tip in ["Bend", "Free", "Missing", ""] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
<Object type="PartDesign::Body" name="Body"/>
<Object type="Sketcher::SketchObject" name="Sketch"/>
<Object type="PartDesign::Pad" name="Pad"/>
<Object type="PartDesign::FeaturePython" name="Bend"/>
<Object type="Part::Feature" name="Free"/>
</Objects><ObjectData Count="5">
<Object name="Body"><Properties Count="3">
<Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Sketch"/><Link value="Pad"/><Link value="Bend"/></LinkList></Property>
<Property name="Tip" type="App::PropertyLink"><Link value="{tip}"/></Property>
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
</Properties></Object>
<Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Pad"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property></Properties></Object>
<Object name="Bend"><Properties Count="2">
<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="BendModule" class="BendProxy"/></Property>
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Bend.Shape.brp"/></Property>
</Properties></Object>
<Object name="Free"><Properties Count="0"/></Object>
</ObjectData></Document>"#
        );
        let brep = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 0 0 0 0 0 1001000 *\n+1 0 *";
        let decoded = decode_entries(&[
            ("Document.xml", document.as_bytes()),
            ("Body.Shape.brp", brep),
            ("Pad.Shape.brp", brep),
            ("Bend.Shape.brp", brep),
        ])
        .expect("synthetic Body");
        let ir = decoded.ir();
        let (id, members, rollback) = ir
            .design
            .containers
            .iter()
            .find_map(|container| match container {
                Container::Ordered {
                    id,
                    kind: OrderedKind::Body,
                    members,
                    rollback,
                    ..
                } => Some((id, members, rollback)),
                _ => None,
            })
            .expect("Body ordered container");
        let names = members
            .iter()
            .map(|member| {
                let Member::Feature(id) = member else {
                    panic!("feature member")
                };
                ir.design
                    .features
                    .iter()
                    .find(|feature| &feature.id == id)
                    .unwrap()
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    .unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "fcstd:native:object#Sketch",
                "fcstd:native:object#Pad",
                "fcstd:native:object#Bend"
            ]
        );
        let bend = ir
            .design
            .features
            .iter()
            .find(|feature| {
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some("fcstd:native:object#Bend")
            })
            .unwrap();
        assert!(
            matches!(&bend.definition.operation, FeatureOperation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::FeaturePython")
        );
        let FeatureOperation::Native { native_options, .. } = &bend.definition.operation else {
            panic!("unexpected branch");
        };
        for option in ["fcstd:Proxy.class", "fcstd:Proxy.module"] {
            assert!(
                native_options.keys().any(|name| name.as_str() == option),
                "{option}"
            );
        }
        let at = if tip == "Bend" {
            assert_eq!(*rollback, Some(Rollback::End));
            Position::After(members[2].clone())
        } else if tip.is_empty() {
            assert_eq!(*rollback, Some(Rollback::Before(members[0].clone())));
            Position::Start(id.clone())
        } else {
            assert!(rollback.is_none());
            Position::After(Member::Container(id.clone()))
        };
        let current = ir.design.scopes[0]
            .current
            .iter()
            .find(|state| state.at == at)
            .expect("Body current state");
        assert_eq!(
            current.bodies,
            ir.geometry
                .bodies
                .iter()
                .map(|body| body.id.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(current.bodies.len(), 1);
        assert!(!ir.design.scopes[0].current.iter().any(|state| state
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some("fcstd:native:object#Pad")));
        let findings = cadmpeg_ir::validate_neutral(ir)
            .expect("validation")
            .findings;
        assert!(
            findings
                .iter()
                .all(|finding| finding.check != Check::Design),
            "{findings:#?}"
        );
        assert_valid_document(ir);
    }
}

/// Asserts that no resolved state record refers to a record its state omits.
#[track_caller]
fn assert_state_records_close(ir: &cadmpeg_ir::CadIr) {
    let findings = cadmpeg_ir::validate_neutral(ir).unwrap().findings;
    assert!(
        !findings
            .iter()
            .any(|finding| finding.rule.as_str()
                == "design.record-resolved-state-references-state-does"),
        "{findings:#?}"
    );
}

#[test]
fn python_member_state_holds_carriers_shared_with_body() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
<Object type="PartDesign::Body" name="Body"/>
<Object type="Sketcher::SketchObject" name="Sketch"/>
<Object type="PartDesign::Pad" name="Pad"/>
<Object type="PartDesign::FeaturePython" name="A"/>
<Object type="PartDesign::FeaturePython" name="B"/>
</Objects><ObjectData Count="5">
<Object name="Body"><Properties Count="3">
<Property name="Group" type="App::PropertyLinkList"><LinkList count="4"><Link value="Sketch"/><Link value="Pad"/><Link value="A"/><Link value="B"/></LinkList></Property>
<Property name="Tip" type="App::PropertyLink"><Link value="B"/></Property>
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
</Properties></Object>
<Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Pad"><Properties Count="0"/></Object>
<Object name="A"><Properties Count="2">
<Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
<Property name="Shape" type="Part::PropertyPartShape"><Part file="A.Shape.brp"/></Property>
</Properties></Object>
<Object name="B"><Properties Count="1">
<Property name="BaseFeature" type="App::PropertyLink"><Link value="A"/></Property>
</Properties></Object>
</ObjectData></Document>"#;
    let decoded = decode_entries(&[
        ("Document.xml", document),
        ("Body.Shape.brp", CYLINDER.as_bytes()),
        ("A.Shape.brp", CYLINDER.as_bytes()),
    ])
    .unwrap();
    let ir = decoded.ir();
    let evaluation = ir
        .design
        .evaluations
        .iter()
        .find(|evaluation| {
            evaluation
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .is_some_and(|id| id.ends_with("#A:Shape"))
        })
        .expect("state after native member A");
    let state = ir
        .resolved_evaluation_state(
            &evaluation.id,
            &cadmpeg_core::decode::ResourceLimits::default(),
        )
        .unwrap();
    assert!(!state.records().curves.is_empty());
    assert!(!state.records().surfaces.is_empty());
    let records = state.records();
    assert!(records.edges.iter().all(|edge| edge
        .curve()
        .is_none_or(|id| { records.curves.iter().any(|curve| &curve.id == id) })));
    assert!(records.faces.iter().all(|face| {
        records
            .surfaces
            .iter()
            .any(|surface| surface.id == face.surface)
    }));
    assert_state_records_close(ir);
}

#[test]
fn group_member_state_holds_carriers_shared_with_body() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
<Object type="PartDesign::Body" name="Body"/>
<Object type="Part::Feature" name="FlatPattern"/>
</Objects><ObjectData Count="2">
<Object name="Body"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
</Properties></Object>
<Object name="FlatPattern"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file="FlatPattern.Shape.brp"/></Property>
</Properties></Object>
</ObjectData></Document>"#;
    let decoded = decode_entries(&[
        ("Document.xml", document),
        ("Body.Shape.brp", CYLINDER.as_bytes()),
        ("FlatPattern.Shape.brp", CYLINDER.as_bytes()),
    ])
    .unwrap();
    let ir = decoded.ir();
    let scope = &ir.design.scopes[0];
    let current = scope
        .current
        .iter()
        .find(|state| {
            state
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("fcstd:native:object#FlatPattern")
        })
        .expect("Group member current state");
    let state = ir
        .resolved_current_state(&scope.definition, &current.at)
        .unwrap();
    let records = state.records();
    assert!(records.edges.iter().any(|edge| {
        edge.id.as_str().contains("%40location")
            && edge.curve().is_some_and(|id| {
                id.as_str()
                    .contains("#FlatPattern:Shape:FlatPattern.Shape.brp:")
                    && records.curves.iter().any(|curve| &curve.id == id)
            })
    }));
    assert!(records.faces.iter().any(|face| {
        face.id.as_str().contains("%40location")
            && face
                .surface
                .as_str()
                .contains("#FlatPattern:Shape:FlatPattern.Shape.brp:")
            && records
                .surfaces
                .iter()
                .any(|surface| surface.id == face.surface)
    }));
    assert_state_records_close(ir);
}
