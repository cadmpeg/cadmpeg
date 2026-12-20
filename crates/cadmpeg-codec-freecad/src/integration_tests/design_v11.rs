// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of every authored fixture.

use std::path::Path;

use super::*;
use cadmpeg_ir::report::check::Check;

#[test]
fn every_fixture_states_at_most_one_scope_that_passes_the_design_rules() {
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/freecad_fcstd/fixtures");
    let mut paths: Vec<_> = std::fs::read_dir(&fixtures)
        .expect("FreeCAD corpus fixtures")
        .map(|entry| entry.expect("fixture entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "FCStd")
        })
        .collect();
    paths.sort();
    assert!(paths
        .iter()
        .any(|path| path.ends_with("design_history.FCStd")));
    for path in paths {
        let bytes = std::fs::read(&path).expect("fixture bytes");
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode fixture");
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
        let bytes = archive_entries(&[
            ("Document.xml", document.as_bytes()),
            ("Body.Shape.brp", brep),
            ("Pad.Shape.brp", brep),
            ("Bend.Shape.brp", brep),
        ]);
        let decoded = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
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

#[test]
fn python_member_state_holds_carriers_shared_with_body() {
    const BREP: &str = "CASCADE Topology V1, (c) Matra-Datavision
Locations 2
1
1 0 0 10
0 1 0 20
0 0 1 30
2 1 1 1 -1 0
Curve2ds 5
1 0 0 1 0
1 0 2 1 0
1 0 0 0 1
1 6.283185307179586 0 0 1
1 3.141592653589793 0.5 0 1
Curves 4
2 0 0 0 0 0 1 1 0 0 0 1 0 1
2 0 0 2 0 0 1 1 0 0 0 1 0 1
1 1 0 0 0 0 1
1 -1 0 0.5 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 3
1 0 0 0 0 0 -1 1 0 0 0 -1 0
1 0 0 2 0 0 1 1 0 0 0 1 0
2 0 0 0 0 0 1 1 0 0 0 1 0 1
Triangulations 0
TShapes 17
Ve 0.0000001 1 0 0 0 0 1001000 *
Ve 0.0000001 1 0 2 0 0 1001000 *
Ve 0.0000001 -1 0 0.5 0 0 1001000 *
Ve 0.0000001 -1 0 1.5 0 0 1001000 *
Ed 0.0000001 1 1 0 1 1 0 0 6.283185307179586 2 1 3 0 0 6.283185307179586 0 1001000 +17 0 -17 0 *
Ed 0.0000001 1 1 0 1 2 0 0 6.283185307179586 2 2 3 0 0 6.283185307179586 0 1001000 +16 0 -16 0 *
Ed 0.0000001 1 1 0 1 3 0 0 2 3 3 4 C0 3 0 0 2 0 1001000 +17 0 -16 0 *
Ed 0.0000001 1 1 0 1 4 0 0 1 2 5 3 0 0 1 0 1001000 +15 0 -14 0 *
Wi 1001000 -13 0 *
Wi 1001000 +12 0 *
Wi 1001000 +13 0 +11 0 -12 0 -11 0 *
Wi 1001000 i10 0 *
Fa 0 0.0000001 1 0 1001000 +9 0 *
Fa 0 0.0000001 2 0 1001000 +8 0 *
Fa 0 0.0000001 3 0 1001000 +7 0 +6 2 *
Sh 1001000 +5 0 +4 0 +3 0 *
So 1001000 +2 0 *
+1 1 *";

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
    let bytes = archive_entries(&[
        ("Document.xml", document),
        ("Body.Shape.brp", BREP.as_bytes()),
        ("A.Shape.brp", BREP.as_bytes()),
    ]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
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
fn group_member_state_holds_carriers_shared_with_body() {
    const BREP: &str = "CASCADE Topology V1, (c) Matra-Datavision
Locations 2
1
1 0 0 10
0 1 0 20
0 0 1 30
2 1 1 1 -1 0
Curve2ds 5
1 0 0 1 0
1 0 2 1 0
1 0 0 0 1
1 6.283185307179586 0 0 1
1 3.141592653589793 0.5 0 1
Curves 4
2 0 0 0 0 0 1 1 0 0 0 1 0 1
2 0 0 2 0 0 1 1 0 0 0 1 0 1
1 1 0 0 0 0 1
1 -1 0 0.5 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 3
1 0 0 0 0 0 -1 1 0 0 0 -1 0
1 0 0 2 0 0 1 1 0 0 0 1 0
2 0 0 0 0 0 1 1 0 0 0 1 0 1
Triangulations 0
TShapes 17
Ve 0.0000001 1 0 0 0 0 1001000 *
Ve 0.0000001 1 0 2 0 0 1001000 *
Ve 0.0000001 -1 0 0.5 0 0 1001000 *
Ve 0.0000001 -1 0 1.5 0 0 1001000 *
Ed 0.0000001 1 1 0 1 1 0 0 6.283185307179586 2 1 3 0 0 6.283185307179586 0 1001000 +17 0 -17 0 *
Ed 0.0000001 1 1 0 1 2 0 0 6.283185307179586 2 2 3 0 0 6.283185307179586 0 1001000 +16 0 -16 0 *
Ed 0.0000001 1 1 0 1 3 0 0 2 3 3 4 C0 3 0 0 2 0 1001000 +17 0 -16 0 *
Ed 0.0000001 1 1 0 1 4 0 0 1 2 5 3 0 0 1 0 1001000 +15 0 -14 0 *
Wi 1001000 -13 0 *
Wi 1001000 +12 0 *
Wi 1001000 +13 0 +11 0 -12 0 -11 0 *
Wi 1001000 i10 0 *
Fa 0 0.0000001 1 0 1001000 +9 0 *
Fa 0 0.0000001 2 0 1001000 +8 0 *
Fa 0 0.0000001 3 0 1001000 +7 0 +6 2 *
Sh 1001000 +5 0 +4 0 +3 0 *
So 1001000 +2 0 *
+1 1 *";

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
    let bytes = archive_entries(&[
        ("Document.xml", document),
        ("Body.Shape.brp", BREP.as_bytes()),
        ("FlatPattern.Shape.brp", BREP.as_bytes()),
    ]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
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
    let findings = cadmpeg_ir::validate_neutral(ir).unwrap().findings;
    assert!(
        !findings
            .iter()
            .any(|finding| finding.rule.as_str()
                == "design.record-resolved-state-references-state-does"),
        "{findings:#?}"
    );
}
