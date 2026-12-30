// SPDX-License-Identifier: Apache-2.0

use super::{
    codes, ctx, decoded_without_a_model, is_local, occurrence, prototype, tree, unresolved,
    IDENTITY, SHIFTED_X,
};
use crate::loss::SldprtLossCode;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::ids::mint;

fn body(id: &str) -> cadmpeg_ir::topology::Body {
    json::from_value(cadmpeg_core::json!({ "id": id, "kind": "solid" })).expect("a body")
}

#[test]
fn a_virtual_component_held_in_the_document_owns_the_bodies_of_its_section() {
    let sections =
        std::collections::BTreeMap::from([("box-sldprt".to_string(), Some("block@7".to_string()))]);
    let text = tree();
    let projection = crate::assembly::native_project(
        &ctx(),
        &text,
        &[crate::assembly::test_tree(&text)],
        &sections,
        None,
    )
    .expect("native project")
    .into_projection();
    let definition = mint::<cadmpeg_ir::ids::ProductDefinitionId>("sldprt:assembly:model#13");
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#11").prototype,
        definition
    );
    assert!(!codes(&projection).contains(
        &SldprtLossCode::AssemblyVirtualComponentsNotTransferred
            .kind()
            .local_code()
            .to_string()
    ));
    let mut decoded = decoded_without_a_model();
    decoded.ir.geometry.bodies = vec![
        body("sldprt:brep:body#3"),
        body("sldprt:brep:body#3@block@7"),
        body("sldprt:brep:body#3@block@70"),
    ];
    projection
        .apply(
            &ctx(),
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            &mut decoded,
        )
        .expect("apply");
    let owner = decoded
        .ir
        .model
        .product_definitions
        .iter()
        .find(|candidate| candidate.id == definition)
        .expect("the virtual component definition");
    let bodies = owner
        .bodies
        .iter()
        .map(cadmpeg_ir::ids::BodyId::as_str)
        .collect::<Vec<_>>();
    assert_eq!(bodies, ["sldprt:brep:body#3@block@7"]);
}

#[test]
fn virtual_component_sections_that_share_a_name_leave_it_unresolved() {
    let sections = std::collections::BTreeMap::from([("box-sldprt".to_string(), None)]);
    let text = tree();
    let projection = crate::assembly::native_project(
        &ctx(),
        &text,
        &[crate::assembly::test_tree(&text)],
        &sections,
        None,
    )
    .expect("native project")
    .into_projection();
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#11").storage,
        unresolved()
    );
    assert!(codes(&projection).contains(
        &SldprtLossCode::AssemblyVirtualComponentsNotTransferred
            .kind()
            .local_code()
            .to_string()
    ));
}

fn virtual_tree() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="17000">
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="6" swDocType="ASSEMBLY" swPath="C:\work\Sub.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="Box^Top.sldprt"/>
  <swFile id="12" swDocType="PART" swPath="Lid^Top.sldprt"/>
  <swFile id="15" swDocType="PART" swPath="Bad^Top.sldprt"/>
  <swFile id="18" swDocType="PART" swPath="Box^Sub.sldprt"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swName="Top" swConfigurationName="Default" swFileRef="9"/>
  <swModel id="11" swName="Top" swConfigurationName="Default" swFileRef="12"/>
  <swModel id="14" swName="Top" swConfigurationName="Default" swFileRef="15"/>
  <swModel id="17" swName="Top" swConfigurationName="Default" swFileRef="18"/>
  <swModel id="5" swName="Top" swConfigurationName="Default" swFileRef="6">
   <swReference id="19" swName="Box^Sub" swReferenceNumber="1" swModelRef="17" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="YES" swTransform="{IDENTITY}"/>
  </swModel>
  <swModel id="2" swName="Top" swConfigurationName="Default" swFileRef="3">
   <swReference id="4" swName="Sub" swReferenceNumber="1" swModelRef="5" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="{IDENTITY}"/>
   <swReference id="7" swName="Box^Top" swReferenceNumber="1" swModelRef="8" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="YES" swTransform="{IDENTITY}"/>
   <swReference id="10" swName="Lid^Top" swReferenceNumber="1" swModelRef="11" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="YES" swTransform="{SHIFTED_X}"/>
   <swReference id="13" swName="Bad^Top" swReferenceNumber="1" swModelRef="14" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="YES" swTransform="{IDENTITY}"/>
  </swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>"#
    )
}

#[test]
fn placed_virtual_documents_decode_into_the_definitions_that_own_them() {
    use crate::test_support::container::{make_block, outer_header, sldprt_with_body};
    use cadmpeg_ir::codec::Codec as _;
    let part = sldprt_with_body(&crate::test_support::parasolid::triangle_body());
    let mut source = outer_header();
    source.extend(make_block(
        0x42,
        "swXmlContents/COMPINSTANCETREE",
        virtual_tree().as_bytes(),
    ));
    for name in ["Box", "Lid", "Spare"] {
        source.extend(make_block(
            0x42,
            &format!("VirtualComp/{name}-sldprt"),
            &part,
        ));
    }
    source.extend(make_block(
        0x42,
        "VirtualComp/Bad-sldprt",
        b"not a document",
    ));
    let decoded = crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(source),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode");
    let model = &decoded.ir().model;
    let geometry = &decoded.ir().geometry;
    let owned = |model_id: &str| {
        model
            .product_definitions
            .iter()
            .find(|definition| {
                definition.id.as_str() == format!("sldprt:assembly:model#{model_id}")
            })
            .map(|definition| definition.bodies.clone())
            .unwrap_or_default()
    };
    let (box_bodies, lid_bodies) = (owned("8"), owned("11"));
    assert_eq!(box_bodies.len(), 1);
    assert_eq!(lid_bodies.len(), 1);
    assert_ne!(box_bodies, lid_bodies);
    assert_eq!(geometry.bodies.len(), 2);
    let prototype = |id: &str| {
        let occurrence = model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id.as_str() == id)
            .expect("occurrence");
        model
            .product_definitions
            .iter()
            .find(|definition| definition.id == occurrence.prototype)
            .expect("prototype definition")
    };
    assert!(is_local(prototype("sldprt:assembly:occurrence#7")));
    assert_eq!(
        prototype("sldprt:assembly:occurrence#19").storage,
        unresolved()
    );
    assert!(decoded.report().losses.iter().any(|loss| loss.code
        == SldprtLossCode::AssemblyVirtualComponentsNotTransferred.kind()
        && loss.message.contains("`Bad^Top`")));
}

fn virtual_part_with_unread_block(unread: &str) -> cadmpeg_ir::codec::DecodeResult {
    use crate::test_support::container::{make_block, outer_header, sldprt_with_body};
    use cadmpeg_ir::codec::Codec as _;
    let mut part = sldprt_with_body(&crate::test_support::parasolid::triangle_body());
    let mut block = make_block(0x43, unread, b"payload bytes");
    block[crate::layout::block_frame_header::CRC32] ^= 0xff;
    part.extend(&block);
    let mut source = outer_header();
    source.extend(make_block(
        0x42,
        "swXmlContents/COMPINSTANCETREE",
        virtual_tree().as_bytes(),
    ));
    source.extend(make_block(0x42, "VirtualComp/Box-sldprt", &part));
    crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(source),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode")
}

fn virtual_box_bodies(decoded: &cadmpeg_ir::codec::DecodeResult) -> usize {
    decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id.as_str() == "sldprt:assembly:model#8")
        .map_or(0, |definition| definition.bodies.len())
}

fn one_unreadable(
    decoded: &cadmpeg_ir::codec::DecodeResult,
) -> &cadmpeg_ir::report::loss::LossNote {
    let code = cadmpeg_ir::unknown::part::record_unreadable_kind();
    let unreadable = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .collect::<Vec<_>>();
    let [loss] = unreadable.as_slice() else {
        panic!("one loss names the component's unread block");
    };
    assert!(decoded
        .ir()
        .native
        .namespace_any("sldprt")
        .unwrap()
        .arenas()["unknowns"]
        .iter()
        .any(|stub| loss.message.contains(&format!(" record={}: ", stub.id()))));
    loss
}

#[test]
fn a_placed_virtual_document_with_an_unread_part_keeps_its_body() {
    let decoded = virtual_part_with_unread_block("Contents/Notes");
    assert_eq!(virtual_box_bodies(&decoded), 1);
    assert!(one_unreadable(&decoded)
        .message
        .contains("part native-block \"Contents/Notes\" stream=\"VirtualComp/Box-sldprt\" "));
}

#[test]
fn a_placed_virtual_document_with_an_unread_partition_chooses_no_active_partition() {
    let decoded = virtual_part_with_unread_block("Contents/Config-1-Partition");
    assert_eq!(virtual_box_bodies(&decoded), 0);
    assert!(one_unreadable(&decoded).message.contains(
        "part native-block \"Contents/Config-1-Partition\" stream=\"VirtualComp/Box-sldprt\" "
    ));
    let unread = SldprtLossCode::ConfigActivePartitionUnread.kind();
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == unread
                && loss.message.contains("of VirtualComp/Box-sldprt")
                && loss.message.contains("Contents/Config-1-Partition")),
        "{:#?}",
        decoded.report().losses
    );
}

#[test]
fn a_body_of_a_placed_virtual_document_that_is_not_transferred_is_counted() {
    use crate::test_support::container::{make_block, outer_header};
    use cadmpeg_ir::codec::Codec as _;
    let mut part = outer_header();
    part.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &crate::test_support::parasolid::sequence::body_without_a_stored_surface(),
    ));
    let mut source = outer_header();
    source.extend(make_block(
        0x42,
        "swXmlContents/COMPINSTANCETREE",
        virtual_tree().as_bytes(),
    ));
    source.extend(make_block(0x42, "VirtualComp/Box-sldprt", &part));
    let decoded = crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(source),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode");
    assert_eq!(virtual_box_bodies(&decoded), 0);
    let code = SldprtLossCode::GeometryBodiesNotTransferred.kind();
    let counted = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .collect::<Vec<_>>();
    assert_eq!(counted.len(), 1, "{:#?}", decoded.report().losses);
}

#[test]
fn a_virtual_component_section_without_a_body_is_reported() {
    let sections =
        std::collections::BTreeMap::from([("box-sldprt".to_string(), Some("block@7".to_string()))]);
    let text = tree();
    let projection = crate::assembly::native_project(
        &ctx(),
        &text,
        &[crate::assembly::test_tree(&text)],
        &sections,
        None,
    )
    .expect("native project")
    .into_projection();
    let mut decoded = decoded_without_a_model();
    projection
        .apply(
            &ctx(),
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            &mut decoded,
        )
        .expect("apply");
    assert!(decoded.body.losses.iter().any(|loss| loss.code
        == SldprtLossCode::AssemblyVirtualComponentsNotTransferred.kind()
        && loss.message.contains("give no decoded body")));
}
