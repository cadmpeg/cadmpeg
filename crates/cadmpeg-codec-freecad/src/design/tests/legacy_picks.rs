// SPDX-License-Identifier: Apache-2.0
//! Legacy selections of Body member states.

use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn legacy_body_member_picks_use_the_pad_state_and_keep_dress_up_outputs() {
    for (kind, parameter) in [("Fillet", "Radius"), ("Chamfer", "Size")] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
 <Object type="PartDesign::{kind}" name="Fillet" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Pad"/><Link value="Fillet"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Fillet"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Body.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value=""/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Pad.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Fillet"><Properties Count="4">
  <Property name="BaseFeature" type="App::PropertyLink"><Link value="Pad"/></Property>
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Pad" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="{parameter}" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Fillet.Shape.brp"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        );
        let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 8
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 0 1001000 +8 0 -7 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +7 0 -8 0 *
Wi 1001000 +6 0 +5 0 *
Fa 0 0.001 1 0 1001000 +4 0 *
Sh 1001000 +3 0 *
So 1001000 +2 0 *
+1 0 *";
        let bytes = archive_entries(&[
            ("Document.xml", document.as_bytes()),
            ("Pad.Shape.brp", brep),
            ("Fillet.Shape.brp", brep),
            ("Body.Shape.brp", brep),
        ]);
        let result = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let ir = result.ir();
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| {
                feature.native_ref.as_ref().map(|id| id.as_str())
                    == Some("fcstd:native:object#Fillet")
            })
            .unwrap();
        let resolved = match &feature.definition.operation {
            FeatureOperation::Fillet(fillet) => match &fillet.sets[0] {
                FilletSet::Edges { edges, .. } => {
                    let Picks::Named(picks) = &edges.picks else {
                        panic!("named edges");
                    };
                    assert_eq!(picks.as_slice().len(), 1);
                    picks.as_slice()[0].resolved.clone().unwrap()
                }
                other => panic!("{other:?}"),
            },
            FeatureOperation::Chamfer(chamfer) => {
                let Picks::Named(picks) = &chamfer.sets[0].edges.picks else {
                    panic!("named edges");
                };
                assert_eq!(picks.as_slice().len(), 1);
                picks.as_slice()[0].resolved.clone().unwrap()
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(resolved.len(), 1);
        let cadmpeg_ir::design::refs::EntityRef::Edge(edge) = &resolved[0] else {
            panic!("edge");
        };
        let pad = ir
            .design
            .features
            .iter()
            .find(|feature| {
                feature.native_ref.as_ref().map(|id| id.as_str()) == Some("fcstd:native:object#Pad")
            })
            .unwrap();
        let evaluation = ir
            .design
            .evaluations
            .iter()
            .find(|evaluation| {
                evaluation.of
                    == cadmpeg_ir::design::refs::Evaluated::State(
                        cadmpeg_ir::design::refs::Position::After(
                            cadmpeg_ir::design::refs::Member::Feature(pad.id.clone()),
                        ),
                    )
            })
            .unwrap();
        let state = ir
            .resolved_evaluation_state(
                &evaluation.id,
                &cadmpeg_core::decode::ResourceLimits::default(),
            )
            .unwrap();
        assert!(state.records().edges.iter().any(|item| &item.id == edge));
        assert!(!ir.geometry.edges.iter().any(|item| &item.id == edge));
        let current = &ir.design.scopes[0].current;
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].bodies.len(), 1);
        assert!(ir
            .geometry
            .bodies
            .iter()
            .any(|body| body.id == current[0].bodies[0]));
        assert_valid_document(ir);
    }
}
