// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::StreamName;

use super::{placement, project, project_with_display};
use crate::container::{Block, BlockName, CompoundStream, ContainerScan, PayloadFamily};
use crate::loss::SldprtLossCode;

/// Rotation of +90 degrees about z, written for row vectors as `SolidWorks`
/// stores it, with a translation of 20 mm along y.
const ROTATED: &str = "0 1 0 0 -1 0 0 0 0 0 1 0 0 0.02 0 1";
const SHIFTED_X: &str = "1 0 0 0 0 1 0 0 0 0 1 0 0.003 0 0 1";
const SHIFTED_X_10: &str = "1 0 0 0 0 1 0 0 0 0 1 0 0.01 0 0 1";
const IDENTITY: &str = "1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1";

/// A top assembly (model 2) that places sub-assembly model 5 twice, a
/// suppressed part, and a hidden virtual part. Model 5 places part model 8 in
/// its `Long` configuration. Model 15 is an inactive flexible configuration of
/// the top assembly and is not walked.
fn tree() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="17000">
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="6" swDocType="ASSEMBLY" swPath="C:\work\Sub.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="C:\work\Pin.SLDPRT"/>
  <swFile id="12" swDocType="PART" swPath="Box^Top.sldprt"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swName="Pin" swConfigurationName="Long" swFileRef="9"/>
  <swModel id="13" swName="Box" swConfigurationName="Default" swFileRef="12"/>
  <swModel id="5" swName="Top" swConfigurationName="Default" swFileRef="6">
   <swReference id="14" swName="Pin" swReferenceNumber="1" swModelRef="8" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="{SHIFTED_X}"/>
  </swModel>
  <swModel id="2" swName="Top" swConfigurationName="Default" swFileRef="3">
   <swReference id="4" swName="Sub" swReferenceNumber="1" swModelRef="5" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="{SHIFTED_X_10}"/>
   <swReference id="7" swName="Sub" swReferenceNumber="2" swModelRef="5" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="{ROTATED}"/>
   <swReference id="10" swName="Pin" swReferenceNumber="2" swModelRef="8" swSuppressed="YES" swHidden="NO" swIsVirtualComponent="NO" swTransform="{IDENTITY}"/>
   <swReference id="11" swName="Box" swReferenceNumber="1" swModelRef="13" swSuppressed="NO" swHidden="YES" swIsVirtualComponent="YES" swTransform="{IDENTITY}"/>
  </swModel>
  <swModel id="15" swName="Top" swConfigurationName="Default-_flexible1" swFileRef="3">
   <swReference id="16" swName="Pin" swReferenceNumber="3" swModelRef="8" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="{IDENTITY}"/>
  </swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
  <swConfiguration id="17" swName="Default-_flexible1" swMostRecentConfiguration="NO" swModelRef="15"/>
 </swConfigurationList>
</swSolidWorks>"#
    )
}

fn ctx() -> cadmpeg_core::decode::DecodeContext<'static> {
    cadmpeg_core::decode::test_support::service_decode_context()
}

fn named_block(section: &str, payload: Vec<u8>) -> Block {
    Block {
        offset: 0,
        type_id: 0x43,
        comp_sz: 0,
        section: BlockName::Named(StreamName::try_from(section.to_owned()).expect("a stream name")),
        family: PayloadFamily::Unknown,
        payload,
        ps_streams: Vec::new(),
        ps_probe_capped: false,
    }
}

fn synthetic_scan(
    blocks: Vec<Block>,
    compound_streams: Vec<CompoundStream>,
) -> ContainerScan<'static> {
    ContainerScan {
        source_image: &[],
        version: 0,
        blocks,
        directory: Vec::new(),
        cache_cells: Vec::new(),
        compound_streams,
        solidworks: crate::container::SolidWorksEnvelopeScan::default(),
        given_up: Vec::new(),
        noncanonical: Vec::new(),
    }
}

/// One part for each component tree stream of `streams` that gives the
/// stream up as `cause` and states `message`, and no other loss: the
/// give-ups are the one loss of the structure.
fn assert_structure_given_up(
    projection: &super::AssemblyProjection,
    message: &str,
    streams: &[&str],
    cause: cadmpeg_ir::unknown::part::Cause,
) {
    assert!(projection.losses().is_empty(), "{:?}", projection.losses());
    assert_eq!(projection.given_up().len(), streams.len());
    for (part, stream) in projection.given_up().iter().zip(streams) {
        let given_up = part.loss();
        assert_eq!(given_up.code, cause.kind());
        assert!(given_up.message.starts_with(&format!(
            "part component-tree {stream:?} stream={stream:?} offset=0 "
        )));
        assert!(given_up
            .message
            .contains(&format!(" record={}: ", part.id())));
        assert!(given_up.message.contains(message));
        assert!(!given_up.message.contains("sldprt:file:"));
    }
}

fn occurrence<'p>(
    projection: &'p super::AssemblyProjection,
    id: &str,
) -> &'p cadmpeg_ir::products::Occurrence {
    projection
        .occurrences()
        .iter()
        .find(|occurrence| occurrence.id.as_str() == id)
        .unwrap_or_else(|| panic!("occurrence {id}"))
}

fn definition<'p>(projection: &'p super::AssemblyProjection, id: &str) -> &'p ProductDefinition {
    projection
        .definitions()
        .iter()
        .find(|definition| definition.id.as_str() == id)
        .unwrap_or_else(|| panic!("definition {id}"))
}

/// The definition the occurrence `id` places.
fn prototype<'p>(projection: &'p super::AssemblyProjection, id: &str) -> &'p ProductDefinition {
    definition(projection, occurrence(projection, id).prototype.as_str())
}

/// The identities of the occurrences the definition `id` owns, in order.
fn owned<'p>(projection: &'p super::AssemblyProjection, id: &str) -> Vec<&'p str> {
    definition(projection, id)
        .occurrences
        .iter()
        .map(cadmpeg_ir::ids::OccurrenceId::as_str)
        .collect()
}

fn is_local(definition: &ProductDefinition) -> bool {
    !matches!(definition.storage, Storage::External(_))
}

fn unresolved() -> Storage {
    Storage::Embedded
}

fn codes(projection: &super::AssemblyProjection) -> Vec<String> {
    projection
        .losses()
        .iter()
        .cloned()
        .chain(
            projection
                .given_up()
                .iter()
                .map(cadmpeg_ir::unknown::part::GivenUpPart::loss),
        )
        .map(|loss| loss.code.local_code().to_string())
        .collect()
}

#[test]
fn a_sub_assembly_placed_twice_states_its_children_once() {
    let projection = project(&ctx(), &tree()).expect("project");
    let ids: Vec<&str> = projection
        .occurrences()
        .iter()
        .map(|occurrence| occurrence.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#14",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    let definitions = projection.definitions();
    assert_eq!(definitions[0].id.as_str(), "sldprt:assembly:model#2");
    assert!(definitions[0].is_root());
    assert_eq!(definitions[1].id.as_str(), "sldprt:assembly:model#5");
    assert_eq!(definitions[1].source_name.as_deref(), Some("Sub"));
    // The pin's document and the virtual part are not read.
    assert_eq!(definitions.len(), 4);
    assert!(
        definitions[2..]
            .iter()
            .all(|row| !is_local(row)
                || row.unstated == Some(cadmpeg_ir::topology::Unstated::Members))
    );
    assert_eq!(
        owned(&projection, "sldprt:assembly:model#2"),
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    assert_eq!(
        owned(&projection, "sldprt:assembly:model#5"),
        ["sldprt:assembly:occurrence#14"]
    );
    let nested = occurrence(&projection, "sldprt:assembly:occurrence#14");
    assert_eq!(nested.name.as_deref(), Some("Pin-1"));
}

#[test]
fn a_placement_is_the_transposed_rotation_and_a_translation_in_millimetres() {
    let rows = placement(ROTATED).expect("placement").affine_rows();
    assert_eq!(
        rows,
        [
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 0.0]
        ]
    );
    let projection = project(&ctx(), &tree()).expect("project");
    let nested = occurrence(&projection, "sldprt:assembly:occurrence#14");
    assert_eq!(
        nested.transform.unwrap().affine_rows(),
        [
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ],
        "a child's placement is relative to the assembly that contains it"
    );
}

#[test]
fn a_placement_with_a_projective_column_or_a_bad_count_is_refused() {
    assert!(placement("1 0 0 0.5 0 1 0 0 0 0 1 0 0 0 0 1").is_none());
    assert!(placement("1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 2").is_none());
    assert!(placement("1 0 0 0 0 1 0 0 0 0 1 0 0 0 0").is_none());
    assert!(placement("1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1 0").is_none());
    assert!(placement("1 0 0 0 0 1 0 0 0 0 1 0 NaN 0 0 1").is_none());
}

#[test]
fn a_leaf_part_is_an_external_document_in_its_configuration() {
    let projection = project(&ctx(), &tree()).expect("project");
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#14").storage,
        Storage::External(ExternalDocument::path(r"C:\work\Pin.SLDPRT").with_object("Long"))
    );
}

#[test]
fn a_suppressed_instance_is_kept_with_its_placement_and_state() {
    let projection = project(&ctx(), &tree()).expect("project");
    let suppressed = occurrence(&projection, "sldprt:assembly:occurrence#10");
    assert_eq!(suppressed.suppressed, Some(true));
    assert_eq!(suppressed.name.as_deref(), Some("Pin-2"));
    assert_eq!(suppressed.transform, placement(IDENTITY));
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#10").storage,
        Storage::External(ExternalDocument::path(r"C:\work\Pin.SLDPRT").with_object("Long"))
    );
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#4").suppressed,
        Some(false)
    );
}

#[test]
fn a_sub_assembly_suppressed_everywhere_keeps_its_instances() {
    let text = tree()
        .replace(
            r#"swName="Sub" swReferenceNumber="1" swModelRef="5" swSuppressed="NO""#,
            r#"swName="Sub" swReferenceNumber="1" swModelRef="5" swSuppressed="YES""#,
        )
        .replace(
            r#"swName="Sub" swReferenceNumber="2" swModelRef="5" swSuppressed="NO""#,
            r#"swName="Sub" swReferenceNumber="2" swModelRef="5" swSuppressed="YES""#,
        );
    let projection = project(&ctx(), &text).expect("project");
    for id in [
        "sldprt:assembly:occurrence#4",
        "sldprt:assembly:occurrence#7",
    ] {
        assert_eq!(occurrence(&projection, id).suppressed, Some(true));
        assert_eq!(
            occurrence(&projection, id).prototype.as_str(),
            "sldprt:assembly:model#5"
        );
    }
    assert_eq!(
        owned(&projection, "sldprt:assembly:model#5"),
        ["sldprt:assembly:occurrence#14"]
    );
    // The instance inside keeps the state the tree gives it; its parent
    // holds it out of the product.
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#14").suppressed,
        Some(false)
    );
}

#[test]
fn virtual_hidden_and_inactive_states_are_reported() {
    let projection = project(&ctx(), &tree()).expect("project");
    assert!(projection
        .occurrences()
        .iter()
        .all(|occurrence| occurrence.id.as_str() != "sldprt:assembly:occurrence#16"));
    let virtual_part = occurrence(&projection, "sldprt:assembly:occurrence#11");
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#11").storage,
        unresolved()
    );
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#11").unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(virtual_part.visible, Some(false));
    let mut expected = vec![
        SldprtLossCode::AssemblyConfigurationsNotTransferred,
        SldprtLossCode::AssemblyDocumentLinkNative,
        SldprtLossCode::AssemblyComponentsExternal,
        SldprtLossCode::AssemblyVirtualComponentsNotTransferred,
    ]
    .into_iter()
    .map(|code| code.kind().local_code().to_string())
    .collect::<Vec<_>>();
    let mut found = codes(&projection);
    expected.sort();
    found.sort();
    assert_eq!(found, expected);
}

#[test]
fn a_tree_without_one_active_configuration_transfers_nothing() {
    let text = tree().replace(
        r#"swMostRecentConfiguration="YES""#,
        r#"swMostRecentConfiguration="NO""#,
    );
    let projection = project(&ctx(), &text).expect("project");
    assert!(projection.occurrences().is_empty());
    assert_eq!(
        codes(&projection),
        [cadmpeg_ir::unknown::part::record_undecoded_kind()
            .local_code()
            .to_string()]
    );
}

#[test]
fn a_reference_to_an_undefined_model_is_omitted_and_reported() {
    let text = tree().replace(r#"swModelRef="5" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="0 1"#, r#"swModelRef="99" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="0 1"#);
    let projection = project(&ctx(), &text).expect("project");
    assert!(projection
        .occurrences()
        .iter()
        .all(|occurrence| !occurrence.id.as_str().ends_with("#7")));
    assert!(codes(&projection).contains(
        &cadmpeg_ir::unknown::part::record_unreadable_kind()
            .local_code()
            .to_string()
    ));
}

fn decoded_without_a_model() -> cadmpeg_ir::codec::Decoded {
    let mut body =
        cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::Geometry {
            geometry_transferred: false,
        });
    for code in super::PART_MODEL_ABSENT {
        body.losses.push(code.note("no model"));
    }
    cadmpeg_ir::codec::Decoded {
        ir: cadmpeg_ir::document::CadIr::empty(),
        body,
        source_fidelity: cadmpeg_ir::SourceFidelity::new(
            cadmpeg_ir::hash::digest::Sha256Digest::digest(b""),
        ),
    }
}

fn remaining_part_losses(decoded: &cadmpeg_ir::codec::Decoded) -> usize {
    let absent = super::PART_MODEL_ABSENT.map(SldprtLossCode::kind);
    decoded
        .body
        .losses
        .iter()
        .filter(|loss| absent.contains(&loss.code))
        .count()
}

#[test]
fn an_assembly_without_its_own_parasolid_model_retires_the_part_model_losses() {
    let mut decoded = decoded_without_a_model();
    project(&ctx(), &tree())
        .expect("project")
        .apply(&ctx(), &mut decoded)
        .expect("apply");
    assert_eq!(remaining_part_losses(&decoded), 0);
    assert_eq!(decoded.ir.model.occurrences.len(), 5);
}

#[test]
fn an_assembly_with_its_own_parasolid_stream_keeps_the_part_model_losses() {
    let mut decoded = decoded_without_a_model();
    let mut projection = project(&ctx(), &tree()).expect("project");
    projection.carries_parasolid = true;
    projection.apply(&ctx(), &mut decoded).expect("apply");
    assert_eq!(remaining_part_losses(&decoded), 3);
}

fn body(id: &str) -> cadmpeg_ir::topology::Body {
    json::from_value(cadmpeg_core::json!({ "id": id, "kind": "solid" })).expect("a body")
}

#[test]
fn a_virtual_component_held_in_the_document_owns_the_bodies_of_its_section() {
    let sections =
        std::collections::BTreeMap::from([("box-sldprt".to_string(), Some("block@7".to_string()))]);
    let text = tree();
    let projection =
        super::native_project(&ctx(), &text, &[super::test_tree(&text)], &sections, None)
            .expect("native project")
            .into_projection();
    let definition = cadmpeg_ir::ids::ProductDefinitionId::mint("sldprt:assembly:model#13")
        .expect("the virtual component definition identity");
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
    projection.apply(&ctx(), &mut decoded).expect("apply");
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
    let projection =
        super::native_project(&ctx(), &text, &[super::test_tree(&text)], &sections, None)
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

/// A top assembly `Top` that places virtual parts `Box`, `Lid` and `Bad`, and
/// sub-assembly `Sub`, whose own virtual part is also named `Box`.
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

/// A decoded assembly placing one virtual part document whose second block,
/// named `unread`, fails its CRC.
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

/// The one `record.unreadable` loss, which names a committed stub.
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
    assert!(decoded.ir().native.0["sldprt"].arenas()["unknowns"]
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
fn a_virtual_component_section_without_a_body_is_reported() {
    let sections =
        std::collections::BTreeMap::from([("box-sldprt".to_string(), Some("block@7".to_string()))]);
    let text = tree();
    let projection =
        super::native_project(&ctx(), &text, &[super::test_tree(&text)], &sections, None)
            .expect("native project")
            .into_projection();
    let mut decoded = decoded_without_a_model();
    projection.apply(&ctx(), &mut decoded).expect("apply");
    assert!(decoded.body.losses.iter().any(|loss| loss.code
        == SldprtLossCode::AssemblyVirtualComponentsNotTransferred.kind()
        && loss.message.contains("give no decoded body")));
}

fn affine(rows: [[f64; 4]; 3]) -> Transform {
    Transform::affine(rows).expect("finite affine rows")
}

#[test]
fn the_component_tree_records_native_structure_and_projects_it() {
    let text = tree();
    let native = super::native_project(
        &ctx(),
        &text,
        &[super::test_tree(&text)],
        &std::collections::BTreeMap::new(),
        None,
    )
    .expect("native project");
    let root_definition = cadmpeg_ir::ids::ProductDefinitionId::mint("sldprt:assembly:model#2")
        .expect("the root definition identity");
    let sub_definition = cadmpeg_ir::ids::ProductDefinitionId::mint("sldprt:assembly:model#5")
        .expect("the sub-assembly definition identity");
    let definitions = native.definitions();
    assert_eq!(definitions.len(), 2);
    assert_eq!(definitions[0].id(), &root_definition);
    assert_eq!(definitions[0].source_name(), Some("Top"));
    assert_eq!(definitions[1].id(), &sub_definition);
    assert_eq!(definitions[1].source_name(), Some("Sub"));

    let placements = native.placements();
    assert_eq!(
        placements
            .iter()
            .map(|placement| placement.id().as_str())
            .collect::<Vec<_>>(),
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#14",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    assert!(matches!(
        placements[0].prototype(),
        super::native::NativePrototype::Local(definition) if definition == &sub_definition
    ));
    assert_eq!(placements[0].owner(), &root_definition);
    assert_eq!(
        placements[0].transform(),
        affine([
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    );
    assert_eq!(placements[0].name(), Some("Sub-1"));
    match placements[1].prototype() {
        super::native::NativePrototype::External { document, object } => {
            assert_eq!(document, r"C:\work\Pin.SLDPRT");
            assert_eq!(object.as_deref(), Some("Long"));
        }
        other => panic!("the pin is an external placement, got {other:?}"),
    }
    assert_eq!(placements[1].owner(), &sub_definition);
    assert_eq!(placements[1].ordinal(), 0);
    assert_eq!(
        placements[1].transform(),
        affine([
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    );
    assert_eq!(placements[1].name(), Some("Pin-1"));
    assert_eq!(placements[2].owner(), &root_definition);
    assert_eq!(
        placements[2].transform(),
        affine([
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 0.0]
        ])
    );
    assert_eq!(placements[2].name(), Some("Sub-2"));
    assert_eq!(placements[3].name(), Some("Pin-2"));
    assert_eq!(placements[3].suppressed(), Some(true));
    assert!(matches!(
        placements[4].prototype(),
        super::native::NativePrototype::Unresolved
    ));
    assert_eq!(placements[4].owner(), &root_definition);
    assert_eq!(placements[4].ordinal(), 3);
    assert_eq!(placements[4].transform(), Transform::identity());
    assert_eq!(placements[4].name(), Some("Box-1"));
    assert_eq!(placements[4].visible(), Some(false));
    assert_eq!(placements[4].suppressed(), Some(false));

    let expected_losses = [
        "The component trees of 1 other configuration(s) are not transferred: \
         `Default-_flexible1`.",
        "1 sub-assembly definition(s) keep their document path and configuration only in \
         native.sldprt/assembly_links; neutral storage holds each as an embedded definition: \
         `sldprt:assembly:model#5`.",
        "2 component occurrence(s) reference 1 external document(s). The referenced documents \
         are not opened.",
        "1 occurrence(s) of virtual components have an unresolved prototype: `Box-1`.",
    ];
    assert_eq!(
        native
            .losses()
            .iter()
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>(),
        expected_losses
    );
    assert_eq!(
        native
            .losses()
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [
            SldprtLossCode::AssemblyConfigurationsNotTransferred.kind(),
            SldprtLossCode::AssemblyDocumentLinkNative.kind(),
            SldprtLossCode::AssemblyComponentsExternal.kind(),
            SldprtLossCode::AssemblyVirtualComponentsNotTransferred.kind(),
        ]
    );

    let projected = native.into_projection();
    let definitions = projected.definitions();
    // The model, the sub-assembly, the pin's document and the virtual part.
    assert_eq!(definitions.len(), 4);
    assert_eq!(definitions[0].id, root_definition.clone());
    assert!(definitions[0].is_root());
    assert_eq!(definitions[0].kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(definitions[0].source_name.as_deref(), Some("Top"));
    assert!(definitions[0].bodies.is_empty());
    assert_eq!(definitions[1].id, sub_definition.clone());
    assert_eq!(definitions[1].source_name.as_deref(), Some("Sub"));

    let occurrences = projected.occurrences();
    assert_eq!(
        occurrences
            .iter()
            .map(|occurrence| occurrence.id.as_str())
            .collect::<Vec<_>>(),
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#14",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    assert_eq!(
        owned(&projected, root_definition.as_str()),
        [
            "sldprt:assembly:occurrence#4",
            "sldprt:assembly:occurrence#7",
            "sldprt:assembly:occurrence#10",
            "sldprt:assembly:occurrence#11",
        ]
    );
    assert_eq!(
        owned(&projected, sub_definition.as_str()),
        ["sldprt:assembly:occurrence#14"]
    );
    assert_eq!(occurrences[0].prototype, sub_definition);
    assert_eq!(
        occurrences[0].transform,
        Some(affine([
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]))
    );
    assert_eq!(occurrences[0].name.as_deref(), Some("Sub-1"));
    assert_eq!(
        prototype(&projected, occurrences[1].id.as_str()).storage,
        Storage::External(ExternalDocument::path(r"C:\work\Pin.SLDPRT").with_object("Long"))
    );
    assert_eq!(
        occurrences[1].transform,
        Some(affine([
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]))
    );
    assert_eq!(occurrences[1].name.as_deref(), Some("Pin-1"));
    assert_eq!(occurrences[1].visible, Some(true));
    assert_eq!(
        occurrences[2].transform,
        Some(affine([
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 0.0]
        ]))
    );
    assert_eq!(occurrences[2].name.as_deref(), Some("Sub-2"));
    assert_eq!(occurrences[3].name.as_deref(), Some("Pin-2"));
    assert_eq!(occurrences[3].suppressed, Some(true));
    assert_eq!(occurrences[3].prototype, occurrences[1].prototype);
    assert_eq!(
        prototype(&projected, occurrences[4].id.as_str()).storage,
        unresolved()
    );
    assert_eq!(occurrences[4].name.as_deref(), Some("Box-1"));
    assert_eq!(occurrences[4].visible, Some(false));
    assert_eq!(occurrences[4].suppressed, Some(false));
    assert_eq!(occurrences[4].transform, Some(Transform::identity()));
    assert_eq!(
        projected
            .losses()
            .iter()
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>(),
        expected_losses
    );
}

#[test]
fn the_component_tree_structure_losses_state_the_exact_message() {
    let stream = super::TREE_SECTION;
    let projection = project(&ctx(), "<notSolidWorks/>").expect("project");
    assert_structure_given_up(
        &projection,
        "The `swXmlContents/COMPINSTANCETREE` section root is `notSolidWorks`. No occurrence \
         is transferred.",
        &[stream],
        cadmpeg_ir::unknown::part::Cause::Undecoded,
    );

    let text = tree().replace(
        r#"swMostRecentConfiguration="YES""#,
        r#"swMostRecentConfiguration="NO""#,
    );
    let projection = project(&ctx(), &text).expect("project");
    assert_structure_given_up(
        &projection,
        "The component tree names 0 active configurations. No occurrence is transferred.",
        &[stream],
        cadmpeg_ir::unknown::part::Cause::Undecoded,
    );

    let text = tree().replace(
        r#"swMostRecentConfiguration="YES" swModelRef="2""#,
        r#"swMostRecentConfiguration="YES" swModelRef="99""#,
    );
    let projection = project(&ctx(), &text).expect("project");
    assert_structure_given_up(
        &projection,
        "The active configuration names model `99`, which the component tree does not define. \
         No occurrence is transferred.",
        &[stream],
        cadmpeg_ir::unknown::part::Cause::Unreadable,
    );
}

#[test]
fn a_document_without_a_component_tree_states_the_exact_structure_loss() {
    let scan = synthetic_scan(
        vec![named_block(super::TREE_SECTION, vec![0xff])],
        Vec::new(),
    );
    let stream = super::TREE_SECTION;
    let projection = super::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert_structure_given_up(
        &projection,
        "The assembly document has no readable `swXmlContents/COMPINSTANCETREE` section. No \
         occurrence, placement, or component reference is transferred.",
        &[stream],
        cadmpeg_ir::unknown::part::Cause::Unreadable,
    );
}

/// A one-mate list: a coincident mate between the instances `Sub-1` and
/// `Sub-2` of an assembly with another name.
fn mate_list() -> Vec<u8> {
    let framed = |text: &str| {
        let mut bytes = vec![0xff, 0xfe, 0xff, u8::try_from(text.len()).expect("short")];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    };
    let mut bytes = vec![0xc8, 0, 0, 0, 1, 0, 0xff, 0xff, 1, 0, 16, 0];
    bytes.extend(b"moMateCoincident");
    bytes.extend([0x06, 0x80]);
    bytes.extend(framed("Coincident1"));
    let mut tail = [0; 163];
    tail[7] = 0x40;
    tail[8] = 30;
    bytes.extend(tail);
    bytes.extend([1, 0, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(framed("Sub-1@Earlier"));
    bytes.extend(framed("Sub-2@Earlier"));
    bytes
}

#[test]
fn mate_records_are_native_records_that_name_root_occurrences() {
    let scan = synthetic_scan(
        vec![
            named_block(super::TREE_SECTION, tree().into_bytes()),
            named_block("Contents/Config-0-MatesList", mate_list()),
            named_block("Contents/Config-0-MatesList__ZLB", mate_list()),
        ],
        Vec::new(),
    );
    let projection = super::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    let [mate] = projection.mates() else {
        panic!("one mate record");
    };
    assert_eq!(mate.configuration, 0);
    assert_eq!(mate.name, "Coincident1");
    assert_eq!(
        mate.components
            .iter()
            .map(|component| component
                .occurrence
                .as_ref()
                .map(cadmpeg_ir::ids::OccurrenceId::as_str))
            .collect::<Vec<_>>(),
        [
            Some("sldprt:assembly:occurrence#4"),
            Some("sldprt:assembly:occurrence#7"),
        ]
    );
    let codes = codes(&projection);
    let code = |code: SldprtLossCode| code.kind().local_code().to_string();
    assert!(codes.contains(&code(SldprtLossCode::AssemblyMatesNotTransferred)));
    assert!(!codes.contains(&code(SldprtLossCode::AssemblyMateUnread)));
}

#[test]
fn a_read_dimension_flip_names_its_assumption() {
    let mut list = mate_list();
    // The same record as a distance mate, with its flip word and close.
    let class = b"moMateDistanceDim_c";
    list.splice(10..28, [19, 0].into_iter().chain(*class));
    list.extend([1, 0, 1, 0, 3, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]);
    let scan = synthetic_scan(
        vec![
            named_block(super::TREE_SECTION, tree().into_bytes()),
            named_block("Contents/Config-0-MatesList", list),
        ],
        Vec::new(),
    );
    let projection = super::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert_eq!(projection.mates()[0].dimension_flip, Some(false));
    assert!(codes(&projection).contains(
        &SldprtLossCode::AssemblyMateFlipAssumed
            .kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn a_further_differing_mate_list_of_one_configuration_is_reported() {
    let mut other = mate_list();
    other.push(0);
    let scan = synthetic_scan(
        vec![
            named_block(super::TREE_SECTION, tree().into_bytes()),
            named_block("Contents/Config-0-MatesList", mate_list()),
            named_block("Contents/Config-0-MatesList__ZLB", other),
        ],
        Vec::new(),
    );
    let projection = super::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert_eq!(projection.mates().len(), 1);
    assert!(codes(&projection).contains(
        &SldprtLossCode::AssemblyMateUnread
            .kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn embedded_documents_and_mate_lists_are_reported_as_not_transferred() {
    let scan = synthetic_scan(
        vec![
            named_block(super::TREE_SECTION, tree().into_bytes()),
            named_block("ImportedComp/Pin.SLDPRT", vec![0]),
            named_block(
                "Contents/Config-0-MatesList",
                b"\0\0\0\0\0\0moMateCoincident".to_vec(),
            ),
        ],
        Vec::new(),
    );
    let projection = super::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert_eq!(projection.occurrences().len(), 5);
    let codes = codes(&projection);
    for code in [
        SldprtLossCode::AssemblyEmbeddedDocumentsNotTransferred,
        SldprtLossCode::AssemblyMatesNotTransferred,
    ] {
        assert!(codes.contains(&code.kind().local_code().to_string()));
    }
}

/// A component tree whose root model 2 places the given `swReference`
/// elements, with part model 8 and the extra models given.
fn tree_with(references: &str, models: &str) -> String {
    format!(
        r#"<swSolidWorks>
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="6" swDocType="ASSEMBLY" swPath="C:\work\Sub.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="C:\work\Pin.SLDPRT"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swFileRef="9"/>
  {models}
  <swModel id="2" swFileRef="3">{references}</swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>"#
    )
}

/// One `swReference` to `model` with the identity `id`.
fn reference(id: &str, model: &str, transform: &str) -> String {
    format!(
        r#"<swReference id="{id}" swName="Pin" swReferenceNumber="{id}" swModelRef="{model}" swTransform="{transform}"/>"#
    )
}

#[test]
fn an_invalid_or_repeated_reference_is_omitted_and_reported() {
    let references = [
        reference("4", "8", IDENTITY),
        reference("4", "8", IDENTITY),
        reference("5", "8", "1 0 0"),
        reference("6", "8", "2 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"),
        reference("a b", "8", IDENTITY),
        r#"<swReference swName="Pin" swModelRef="8"/>"#.to_owned(),
    ]
    .concat();
    let projection = project(&ctx(), &tree_with(&references, "")).expect("project");
    assert_eq!(projection.occurrences().len(), 1);
    for id in [
        "sldprt:assembly:occurrence#5",
        "sldprt:assembly:occurrence#6",
    ] {
        assert_eq!(charges(&projection, id).len(), 1, "{id}");
    }
    let unresolved = projection
        .losses()
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::AssemblyPlacementUnresolved.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert!(unresolved
        .iter()
        .any(|message| message.starts_with("2 component instance(s) have no valid identity")));
    assert!(unresolved
        .iter()
        .any(|message| message.starts_with("1 component instance(s) repeat")));
}

#[test]
fn a_reference_cycle_is_omitted_and_reported() {
    let models = format!(
        r#"<swModel id="5" swFileRef="6">{}</swModel>"#,
        reference("7", "5", IDENTITY)
    );
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", IDENTITY), &models)).expect("project");
    assert_eq!(projection.occurrences().len(), 1);
    assert!(codes(&projection).contains(
        &cadmpeg_ir::unknown::part::record_unreadable_kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn a_deep_sub_assembly_chain_is_refused_by_the_nesting_limit() {
    let depth = cadmpeg_core::decode::ResourceLimits::service().max_recursion_depth + 1;
    let mut models = String::new();
    for level in 0..depth {
        let next = reference(&format!("r{level}"), &format!("m{}", level + 1), IDENTITY);
        std::fmt::Write::write_fmt(
            &mut models,
            format_args!(r#"<swModel id="m{level}" swFileRef="6">{next}</swModel>"#),
        )
        .expect("write to a string");
    }
    let text = tree_with(&reference("r", "m0", IDENTITY), &models);
    let error = project(&ctx(), &text).expect_err("the nesting limit refuses the chain");
    assert!(matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)));
}

#[test]
fn an_assembly_document_type_without_instances_is_a_local_definition() {
    let models = r#"<swModel id="5" swFileRef="6"/>"#;
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", IDENTITY), models)).expect("project");
    assert!(is_local(prototype(
        &projection,
        "sldprt:assembly:occurrence#4"
    )));
}

#[test]
fn each_flexible_occurrence_is_reported_with_its_sub_assembly_placements_kept() {
    let sub_assembly = format!(
        r#"<swModel id="5" swFileRef="6"><swReference id="14" swName="Pin" swReferenceNumber="1" swModelRef="8" swTransform="{SHIFTED_X}"/></swModel>"#
    );
    let placed = |id: &str, flexible: &str| {
        format!(
            r#"<swReference id="{id}" swName="Sub" swReferenceNumber="{id}" swModelRef="5"{flexible} swTransform="{IDENTITY}"/>"#
        )
    };
    let flexible = SldprtLossCode::AssemblyFlexiblePlacementsNotTransferred
        .kind()
        .local_code()
        .to_string();

    let references = [
        placed("4", r#" swFlexible="YES""#),
        placed("7", r#" swFlexible="NO""#),
        placed("10", ""),
        placed("11", r#" swFlexible="YES""#),
    ]
    .concat();
    let projection = project(&ctx(), &tree_with(&references, &sub_assembly)).expect("project");
    let messages = projection
        .losses()
        .iter()
        .filter(|loss| loss.code.local_code() == flexible)
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].starts_with("2 occurrence(s) are flexible or hold"));
    assert!(messages[0].contains("Sub-4"));
    assert!(messages[0].contains("Sub-11"));
    assert!(!messages[0].contains("Sub-7"));
    assert!(!messages[0].contains("Sub-10"));
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#14").transform,
        placement(SHIFTED_X)
    );

    let rigid = [placed("7", r#" swFlexible="NO""#), placed("10", "")].concat();
    let projection = project(&ctx(), &tree_with(&rigid, &sub_assembly)).expect("project");
    assert!(!codes(&projection).contains(&flexible));
}

#[test]
fn a_bill_of_materials_exclusion_and_visibility_are_reported() {
    let references = format!(
        r#"<swReference id="4" swName="Pin" swReferenceNumber="1" swModelRef="8" swHidden="NO" swExcludeFromBOM="YES" swTransform="{IDENTITY}"/>"#
    );
    let projection = project(&ctx(), &tree_with(&references, "")).expect("project");
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#4").visible,
        Some(true)
    );
    assert!(codes(&projection).contains(
        &SldprtLossCode::AssemblyBomExclusionNotTransferred
            .kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn a_tree_that_is_not_xml_states_the_exact_structure_loss() {
    let projection = project(&ctx(), "<swSolidWorks>").expect("project");
    assert_structure_given_up(
        &projection,
        "The `swXmlContents/COMPINSTANCETREE` section is not well-formed XML. No occurrence is \
         transferred.",
        &[super::TREE_SECTION],
        cadmpeg_ir::unknown::part::Cause::Unreadable,
    );
}

#[test]
fn a_container_only_decode_reads_no_assembly_structure() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let context = cadmpeg_core::decode::DecodeContext::new(
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
        cadmpeg_core::decode::DecodeDepth::Container,
    );
    let scan = synthetic_scan(
        vec![named_block(super::TREE_SECTION, tree().into_bytes())],
        Vec::new(),
    );
    assert!(super::read(&context, &scan).expect("read").is_none());
}

#[test]
fn a_mate_list_without_a_mate_class_makes_an_assembly_without_a_mates_loss() {
    let scan = synthetic_scan(
        vec![
            named_block(super::TREE_SECTION, tree().into_bytes()),
            named_block("contents\\config-0-mateslist", vec![0; 6]),
        ],
        Vec::new(),
    );
    let projection = super::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert!(!codes(&projection).contains(
        &SldprtLossCode::AssemblyMatesNotTransferred
            .kind()
            .local_code()
            .to_string()
    ));
}

#[test]
fn wrapped_section_names_are_the_tree_a_mate_list_and_an_embedded_document() {
    let scan = synthetic_scan(
        vec![
            named_block("swXmlContents/COMPINSTANCETREE__ZLB", tree().into_bytes()),
            named_block("Box.SLDASM__ZLB", vec![0]),
            named_block(
                "Contents/Config-0-MatesList__ZLB",
                b"\0\0\0\0\0\0moMateCoincident".to_vec(),
            ),
        ],
        Vec::new(),
    );
    let projection = super::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert_eq!(projection.occurrences().len(), 5);
    let codes = codes(&projection);
    for code in [
        SldprtLossCode::AssemblyEmbeddedDocumentsNotTransferred,
        SldprtLossCode::AssemblyMatesNotTransferred,
    ] {
        assert!(codes.contains(&code.kind().local_code().to_string()));
    }
}

#[test]
fn a_document_with_different_trees_states_the_exact_structure_loss() {
    let scan = synthetic_scan(
        vec![
            named_block(super::TREE_SECTION, tree().into_bytes()),
            named_block(
                "swXmlContents/COMPINSTANCETREE__ZLB",
                tree_with("", "").into_bytes(),
            ),
        ],
        Vec::new(),
    );
    let projection = super::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly document");
    assert_structure_given_up(
        &projection,
        "The document holds different `swXmlContents/COMPINSTANCETREE` sections. No occurrence \
         is transferred.",
        &[super::TREE_SECTION, "swXmlContents/COMPINSTANCETREE__ZLB"],
        cadmpeg_ir::unknown::part::Cause::Undecoded,
    );
}

#[test]
fn a_repeated_model_identity_states_the_exact_structure_loss() {
    let models = r#"<swModel id="8" swFileRef="9"/>"#;
    let projection =
        project(&ctx(), &tree_with(&reference("4", "8", IDENTITY), models)).expect("project");
    assert_structure_given_up(
        &projection,
        "The component tree repeats the `swModel` id `8`. No occurrence is transferred.",
        &[super::TREE_SECTION],
        cadmpeg_ir::unknown::part::Cause::Unreadable,
    );
}

#[test]
fn a_model_without_a_document_type_that_places_instances_is_a_sub_assembly() {
    let models = format!(
        r#"<swModel id="5">{}</swModel>"#,
        reference("7", "8", IDENTITY)
    );
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", IDENTITY), &models)).expect("project");
    assert!(is_local(prototype(
        &projection,
        "sldprt:assembly:occurrence#4"
    )));
}

#[test]
fn a_mirrored_placement_is_omitted_and_reported_as_mirrored() {
    let mirrored = "-1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1";
    let projection =
        project(&ctx(), &tree_with(&reference("4", "8", mirrored), "")).expect("project");
    assert!(projection
        .occurrences()
        .iter()
        .all(|occurrence| occurrence.id.as_str() != "sldprt:assembly:occurrence#4"));
    assert!(projection.losses().iter().any(|loss| loss.code
        == SldprtLossCode::AssemblyPlacementUnresolved.kind()
        && loss
            .message
            .contains("1 component instance(s) have a mirrored placement")));
}

/// The give-ups of the projection that name `id` given up.
fn charges<'p>(projection: &'p super::AssemblyProjection, id: &str) -> Vec<&'p str> {
    let head = format!("record {id} ");
    projection
        .losses()
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .filter(|loss| loss.message.starts_with(&head))
        .map(|loss| loss.message.as_str())
        .collect()
}

fn placed(projection: &super::AssemblyProjection, id: &str) -> bool {
    projection
        .occurrences()
        .iter()
        .any(|occurrence| occurrence.id.as_str() == id)
}

#[test]
fn an_instance_without_a_valid_placement_is_given_up_by_its_occurrence_id() {
    let references = [
        reference("4", "8", IDENTITY),
        reference("5", "8", "1 0 0"),
        reference("6", "99", IDENTITY),
        r#"<swReference id="9" swName="Pin" swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"/>"#
            .to_owned(),
    ]
    .concat();
    let projection = project(&ctx(), &tree_with(&references, "")).expect("project");
    assert!(placed(&projection, "sldprt:assembly:occurrence#4"));
    assert!(charges(&projection, "sldprt:assembly:occurrence#4").is_empty());
    for id in [
        "sldprt:assembly:occurrence#5",
        "sldprt:assembly:occurrence#6",
        "sldprt:assembly:occurrence#9",
    ] {
        assert!(!placed(&projection, id), "{id} is placed");
        assert_eq!(charges(&projection, id).len(), 1, "{id}");
    }
}

#[test]
fn a_given_up_occurrence_id_is_not_placed_by_a_later_instance() {
    let references = [reference("4", "8", "1 0 0"), reference("4", "8", IDENTITY)].concat();
    let projection = project(&ctx(), &tree_with(&references, "")).expect("project");
    assert!(!placed(&projection, "sldprt:assembly:occurrence#4"));
    assert_eq!(
        charges(&projection, "sldprt:assembly:occurrence#4").len(),
        1
    );
}

#[test]
fn an_omitted_sub_assembly_instance_keeps_the_instances_its_model_places() {
    let models = format!(
        r#"<swModel id="5" swFileRef="6">{}</swModel>"#,
        reference("7", "8", IDENTITY)
    );
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", "1 0 0"), &models)).expect("project");
    assert!(!placed(&projection, "sldprt:assembly:occurrence#4"));
    assert_eq!(
        charges(&projection, "sldprt:assembly:occurrence#4").len(),
        1
    );
    assert!(placed(&projection, "sldprt:assembly:occurrence#7"));
    assert_eq!(
        owned(&projection, "sldprt:assembly:model#5"),
        ["sldprt:assembly:occurrence#7"]
    );
}

#[test]
fn an_instance_that_closes_a_cycle_is_given_up_by_its_occurrence_id() {
    let models = format!(
        r#"<swModel id="5" swFileRef="6">{}</swModel>"#,
        reference("7", "5", IDENTITY)
    );
    let projection =
        project(&ctx(), &tree_with(&reference("4", "5", IDENTITY), &models)).expect("project");
    assert!(placed(&projection, "sldprt:assembly:occurrence#4"));
    assert!(!placed(&projection, "sldprt:assembly:occurrence#7"));
    assert_eq!(
        charges(&projection, "sldprt:assembly:occurrence#7").len(),
        1
    );
}

#[test]
fn an_instance_without_an_identity_or_with_a_repeated_one_charges_no_record() {
    let references = [
        reference("4", "8", IDENTITY),
        reference("4", "8", IDENTITY),
        reference("a b", "8", IDENTITY),
        r#"<swReference swName="Pin" swModelRef="8"/>"#.to_owned(),
    ]
    .concat();
    let projection = project(&ctx(), &tree_with(&references, "")).expect("project");
    assert_eq!(projection.occurrences().len(), 1);
    assert!(projection
        .losses()
        .iter()
        .all(|loss| loss.code != cadmpeg_ir::unknown::part::record_unreadable_kind()));
}

#[test]
fn an_active_model_whose_id_is_not_a_decimal_is_given_up_as_unreadable() {
    let text = tree_with("", "")
        .replace(r#"<swModel id="2""#, r#"<swModel id="2#2""#)
        .replace(r#"swModelRef="2""#, r#"swModelRef="2#2""#);
    let projection = project(&ctx(), &text).expect("project");
    assert_structure_given_up(
        &projection,
        "The active configuration's model `2#2` has no valid identity. No occurrence is \
         transferred.",
        &[super::TREE_SECTION],
        cadmpeg_ir::unknown::part::Cause::Unreadable,
    );
}

/// Column-vector rows of a rotation of +90 degrees about z.
pub(super) const TURN_Z: [[f64; 3]; 3] = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
/// Column-vector rows of a rotation of +90 degrees about x.
const TURN_X: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];
/// `TURN_Z` times `TURN_X`.
const TURN_ZX: [[f64; 3]; 3] = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

/// One display data instance record as `sldprt.md` §11.6 states it, after a
/// class reference tag. The translation is in metres.
pub(super) fn display_record(
    path: &str,
    rotation: Option<[[f64; 3]; 3]>,
    translation: [f64; 3],
) -> Vec<u8> {
    let units = path.encode_utf16().collect::<Vec<_>>();
    let mut bytes = vec![0x39, 0x80, 0xff, 0xfe, 0xff];
    bytes.push(u8::try_from(units.len()).expect("a short path"));
    bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    bytes.push(u8::from(rotation.is_some()));
    let columns = rotation
        .iter()
        .flat_map(|rows| (0..3).flat_map(move |column| rows.map(|row| row[column])));
    for value in columns.chain(translation).chain([1.0]) {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

/// Assert that the occurrence `id` has the placement `rows`, in millimetres.
fn assert_placed(projection: &super::AssemblyProjection, id: &str, rows: [[f64; 4]; 3]) {
    let actual = occurrence(projection, id)
        .transform
        .expect("a placement")
        .affine_rows();
    for (actual, expected) in actual.iter().flatten().zip(rows.iter().flatten()) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "{id}: {actual} {expected}"
        );
    }
}

fn sub_instance(id: &str, name: &str, model: &str, flexible: &str, transform: &str) -> String {
    format!(
        r#"<swReference id="{id}" swName="{name}" swReferenceNumber="{id}" swModelRef="{model}" swFlexible="{flexible}" swTransform="{transform}"/>"#
    )
}

/// Sub-assembly model 5 places `Pin-14` 3 mm along x and `Pin-15` at the
/// origin.
fn two_pins() -> String {
    format!(
        r#"<swModel id="5" swFileRef="6">{}{}</swModel>"#,
        reference("14", "8", SHIFTED_X),
        reference("15", "8", IDENTITY)
    )
}

/// A flexible instance `Sub-4`, turned about z, and a rigid instance `Sub-7`
/// of model 5.
fn one_flexible_tree() -> String {
    let references = [
        sub_instance("4", "Sub", "5", "YES", ROTATED),
        sub_instance("7", "Sub", "5", "NO", IDENTITY),
    ]
    .concat();
    tree_with(&references, &two_pins())
}

/// `Sub-4` moved `Pin-14` to 5 mm along x, and turned `Pin-15` about x and
/// moved it 7 mm along z. The records hold placements from the root.
fn moved_records() -> [Vec<u8>; 3] {
    [
        display_record("Sub-4@Top", Some(TURN_Z), [0.0, 0.02, 0.0]),
        display_record("Sub-4@Top/Pin-14@Sub", Some(TURN_Z), [0.0, 0.025, 0.0]),
        display_record("Sub-4@Top/Pin-15@Sub", Some(TURN_ZX), [0.0, 0.02, 0.007]),
    ]
}

fn flexible_loss_messages(projection: &super::AssemblyProjection) -> Vec<String> {
    let code = SldprtLossCode::AssemblyFlexiblePlacementsNotTransferred.kind();
    projection
        .losses()
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_moved_flexible_instance_has_its_own_definition_with_solved_placements() {
    let display = moved_records().concat();
    let projection = project_with_display(&ctx(), &one_flexible_tree(), &display).expect("project");

    assert!(flexible_loss_messages(&projection).is_empty());
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#4")
            .id
            .as_str(),
        "sldprt:assembly:solved-model#5-4"
    );
    assert_eq!(
        owned(&projection, "sldprt:assembly:solved-model#5-4"),
        [
            "sldprt:assembly:solved-occurrence#14-4",
            "sldprt:assembly:solved-occurrence#15-4"
        ]
    );
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#14-4",
        [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    );
    let [x, y, z] = TURN_X;
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#15-4",
        [
            [x[0], x[1], x[2], 0.0],
            [y[0], y[1], y[2], 0.0],
            [z[0], z[1], z[2], 7.0],
        ],
    );
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#4").transform,
        placement(ROTATED)
    );
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#7")
            .id
            .as_str(),
        "sldprt:assembly:model#5"
    );
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#14").transform,
        placement(SHIFTED_X)
    );
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#15").transform,
        placement(IDENTITY)
    );
}

#[test]
fn a_flexible_instance_that_moved_no_component_shares_the_model_definition() {
    let display = [
        display_record("Sub-4@Top", Some(TURN_Z), [0.0, 0.02, 0.0]),
        display_record("Sub-4@Top/Pin-14@Sub", Some(TURN_Z), [0.0, 0.023, 0.0]),
        display_record("Sub-4@Top/Pin-15@Sub", Some(TURN_Z), [0.0, 0.02, 0.0]),
    ]
    .concat();
    let projection = project_with_display(&ctx(), &one_flexible_tree(), &display).expect("project");

    assert!(flexible_loss_messages(&projection).is_empty());
    for id in [
        "sldprt:assembly:occurrence#4",
        "sldprt:assembly:occurrence#7",
    ] {
        assert_eq!(
            prototype(&projection, id).id.as_str(),
            "sldprt:assembly:model#5"
        );
    }
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#14").transform,
        placement(SHIFTED_X)
    );
}

#[test]
fn a_component_without_one_display_record_keeps_its_model_placement() {
    let [flexible, first, second] = moved_records();
    let conflicting = display_record("Sub-4@Top/Pin-15@Sub", None, [0.0, 0.0, 0.0]);
    for others in [Vec::new(), [second, conflicting].concat()] {
        let display = [flexible.clone(), first.clone(), others].concat();
        let projection =
            project_with_display(&ctx(), &one_flexible_tree(), &display).expect("project");

        let messages = flexible_loss_messages(&projection);
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains("`Sub-4`"), "{}", messages[0]);
        assert_placed(
            &projection,
            "sldprt:assembly:solved-occurrence#14-4",
            [
                [1.0, 0.0, 0.0, 5.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
        );
        assert_eq!(
            occurrence(&projection, "sldprt:assembly:solved-occurrence#15-4").transform,
            placement(IDENTITY)
        );
    }
}

#[test]
fn a_flexible_instance_that_the_display_data_places_elsewhere_is_not_solved() {
    let [_, first, second] = moved_records();
    let elsewhere = display_record("Sub-4@Top", Some(TURN_Z), [0.0, 0.021, 0.0]);
    for flexible in [Vec::new(), elsewhere] {
        let display = [flexible, first.clone(), second.clone()].concat();
        let projection =
            project_with_display(&ctx(), &one_flexible_tree(), &display).expect("project");

        assert_eq!(flexible_loss_messages(&projection).len(), 1);
        assert_eq!(
            prototype(&projection, "sldprt:assembly:occurrence#4")
                .id
                .as_str(),
            "sldprt:assembly:model#5"
        );
        assert_eq!(
            occurrence(&projection, "sldprt:assembly:occurrence#14").transform,
            placement(SHIFTED_X)
        );
    }
}

/// Model 20 places `Sub-21`, a flexible instance of model 5, and the root
/// places it as `Hub-30` (rigid) and `Hub-31` (flexible).
#[test]
fn flexible_instances_in_sub_assemblies_are_solved_for_each_path() {
    let models = format!(
        r#"{}<swModel id="20" swFileRef="6">{}</swModel>"#,
        two_pins(),
        sub_instance("21", "Sub", "5", "YES", IDENTITY)
    );
    let references = [
        sub_instance("30", "Hub", "20", "NO", SHIFTED_X_10),
        sub_instance("31", "Hub", "20", "YES", IDENTITY),
    ]
    .concat();
    let display = [
        display_record("Hub-30@Top/Sub-21@Hub", None, [0.01, 0.0, 0.0]),
        display_record("Hub-30@Top/Sub-21@Hub/Pin-14@Sub", None, [0.014, 0.0, 0.0]),
        display_record("Hub-30@Top/Sub-21@Hub/Pin-15@Sub", None, [0.01, 0.0, 0.0]),
        display_record("Hub-31@Top", None, [0.0, 0.0, 0.0]),
        display_record("Hub-31@Top/Sub-21@Hub", None, [0.0, 0.002, 0.0]),
        display_record(
            "Hub-31@Top/Sub-21@Hub/Pin-14@Sub",
            None,
            [0.006, 0.002, 0.0],
        ),
        display_record("Hub-31@Top/Sub-21@Hub/Pin-15@Sub", None, [0.0, 0.002, 0.0]),
    ]
    .concat();
    let projection =
        project_with_display(&ctx(), &tree_with(&references, &models), &display).expect("project");

    assert!(flexible_loss_messages(&projection).is_empty());
    let along = |x: f64, y: f64| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, 0.0]];
    assert_eq!(
        owned(&projection, "sldprt:assembly:solved-model#20-30"),
        ["sldprt:assembly:solved-occurrence#21-30"]
    );
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#14-21-30",
        along(4.0, 0.0),
    );
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#21-31",
        along(0.0, 2.0),
    );
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#14-21-31",
        along(6.0, 0.0),
    );
    assert_eq!(
        prototype(&projection, "sldprt:assembly:solved-occurrence#21-31")
            .id
            .as_str(),
        "sldprt:assembly:solved-model#5-21-31"
    );
}

#[test]
fn a_rigid_instance_that_no_record_reaches_below_is_reported() {
    let models = format!(
        r#"{}<swModel id="20" swFileRef="6">{}</swModel>"#,
        two_pins(),
        sub_instance("21", "Sub", "5", "YES", IDENTITY)
    );
    let references = sub_instance("30", "Hub", "20", "NO", SHIFTED_X_10);
    let projection = project(&ctx(), &tree_with(&references, &models)).expect("project");

    let messages = flexible_loss_messages(&projection);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("`Hub-30`"), "{}", messages[0]);
    assert_eq!(
        prototype(&projection, "sldprt:assembly:occurrence#30")
            .id
            .as_str(),
        "sldprt:assembly:model#20"
    );
}

#[test]
fn the_display_data_section_of_a_scanned_assembly_places_flexible_components() {
    let tree = one_flexible_tree();
    let scan = synthetic_scan(
        vec![
            named_block("swXmlContents/COMPINSTANCETREE", tree.into_bytes()),
            named_block("Contents/DisplayLists", moved_records().concat()),
        ],
        Vec::new(),
    );
    let projection = super::read(&ctx(), &scan)
        .expect("read")
        .expect("an assembly");

    assert!(flexible_loss_messages(&projection).is_empty());
    assert_placed(
        &projection,
        "sldprt:assembly:solved-occurrence#14-4",
        [
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    );
}

#[test]
fn subassembly_link_keeps_path_configuration_and_children() {
    let projection = project(&ctx(), &tree()).unwrap();
    assert_eq!(projection.links.len(), 1);
    let link = &projection.links[0];
    assert_eq!(
        link.document,
        ExternalDocument::path(r"C:\work\Sub.SLDASM").with_object("Default")
    );
    let subassembly = definition(&projection, link.definition.as_str());
    assert_eq!(subassembly.occurrences.len(), 1);
    assert!(projection
        .losses()
        .iter()
        .any(|loss| loss.code == SldprtLossCode::AssemblyDocumentLinkNative.kind()));
}

#[test]
fn subassembly_link_without_configuration_keeps_path() {
    let xml = tree().replace(
        "swConfigurationName=\"Default\" swFileRef=\"6\"",
        "swFileRef=\"6\"",
    );
    let projection = project(&ctx(), &xml).unwrap();
    assert_eq!(projection.links.len(), 1);
    assert_eq!(
        projection.links[0].document,
        ExternalDocument::path(r"C:\work\Sub.SLDASM")
    );
}

/// The losses of `projection` whose code is `code`.
fn losses_of(projection: &super::AssemblyProjection, code: SldprtLossCode) -> Vec<&str> {
    projection
        .losses()
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

/// The one loss that reports `definitions` sub-assembly definitions without
/// a readable document path, and no native link.
fn assert_link_unread(projection: &super::AssemblyProjection, definitions: &str) {
    assert!(projection.links.is_empty());
    assert!(losses_of(projection, SldprtLossCode::AssemblyDocumentLinkNative).is_empty());
    assert_eq!(
        losses_of(projection, SldprtLossCode::AssemblyDocumentLinkUnread),
        [format!(
            "1 sub-assembly definition(s) name no readable document path; their document \
             identity is not transferred: {definitions}."
        )]
    );
}

#[test]
fn subassembly_without_path_reports_its_document_identity_unread() {
    let xml = tree().replace(r#"swPath="C:\work\Sub.SLDASM""#, r#"swPath=" ""#);
    let projection = project(&ctx(), &xml).unwrap();
    assert_link_unread(&projection, "`sldprt:assembly:model#5`");
}

#[test]
fn subassembly_without_a_file_entry_reports_its_document_identity_unread() {
    let missing = tree().replace(
        r#"<swFile id="6" swDocType="ASSEMBLY" swPath="C:\work\Sub.SLDASM"/>"#,
        "",
    );
    assert_link_unread(
        &project(&ctx(), &missing).unwrap(),
        "`sldprt:assembly:model#5`",
    );
    let models = format!(
        r#"<swModel id="5">{}</swModel>"#,
        reference("7", "8", IDENTITY)
    );
    let unreferenced =
        project(&ctx(), &tree_with(&reference("4", "5", IDENTITY), &models)).unwrap();
    assert_link_unread(&unreferenced, "`sldprt:assembly:model#5`");
}

#[test]
fn two_instances_of_one_subassembly_share_one_link_and_one_loss() {
    let models = format!(
        r#"<swModel id="5" swConfigurationName="Long" swFileRef="6">{}</swModel>"#,
        reference("7", "8", IDENTITY)
    );
    let references = [
        reference("4", "5", IDENTITY),
        reference("10", "5", SHIFTED_X),
    ]
    .concat();
    let projection = project(&ctx(), &tree_with(&references, &models)).unwrap();
    assert_eq!(projection.links.len(), 1);
    assert_eq!(projection.links[0].id, "sldprt:assembly:link#5");
    assert_eq!(
        losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkNative),
        [
            "1 sub-assembly definition(s) keep their document path and configuration only in \
          native.sldprt/assembly_links; neutral storage holds each as an embedded definition: \
          `sldprt:assembly:model#5`."
        ]
    );
}

#[test]
fn the_root_definition_records_no_document_link() {
    let projection = project(&ctx(), &tree_with(&reference("4", "8", IDENTITY), "")).unwrap();
    assert!(projection.links.is_empty());
    assert!(losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkNative).is_empty());
    assert!(losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkUnread).is_empty());
}

/// A component tree whose root places the assembly model 5 of the document
/// `Sub^Top.SLDASM`; `flag` is the instance's `swIsVirtualComponent` value.
fn virtual_subassembly_tree(flag: &str) -> String {
    format!(
        r#"<swSolidWorks>
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="6" swDocType="ASSEMBLY" swPath="Sub^Top.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="C:\work\Pin.SLDPRT"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swFileRef="9"/>
  <swModel id="5" swConfigurationName="Default" swFileRef="6">{child}</swModel>
  <swModel id="2" swFileRef="3">
   <swReference id="4" swName="Sub" swReferenceNumber="1" swModelRef="5" swIsVirtualComponent="{flag}" swTransform="{IDENTITY}"/>
  </swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>"#,
        child = reference("7", "8", IDENTITY)
    )
}

#[test]
fn a_virtual_subassembly_records_no_document_link() {
    for flag in ["YES", "NO"] {
        let projection = project(&ctx(), &virtual_subassembly_tree(flag)).unwrap();
        assert!(projection.links.is_empty(), "{flag}");
        assert!(
            losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkNative).is_empty(),
            "{flag}"
        );
        assert!(
            losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkUnread).is_empty(),
            "{flag}"
        );
        assert_eq!(
            owned(&projection, "sldprt:assembly:model#5").len(),
            1,
            "{flag}"
        );
    }
}

#[test]
fn a_virtual_flag_on_a_linked_subassembly_records_no_document_link() {
    let text = virtual_subassembly_tree("YES").replace("Sub^Top.SLDASM", r"C:\work\Sub.SLDASM");
    let projection = project(&ctx(), &text).unwrap();
    assert!(projection.links.is_empty());
}

#[test]
fn a_mirrored_subassembly_keeps_its_link_and_its_child_occurrences() {
    let mirrored = "-1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1";
    let models = format!(
        r#"<swModel id="5" swConfigurationName="Default" swFileRef="6">{}</swModel>"#,
        reference("7", "8", IDENTITY)
    );
    let projection = project(&ctx(), &tree_with(&reference("4", "5", mirrored), &models)).unwrap();
    assert!(!placed(&projection, "sldprt:assembly:occurrence#4"));
    assert!(projection
        .occurrences()
        .iter()
        .all(|occurrence| occurrence.prototype.as_str() != "sldprt:assembly:model#5"));
    assert_eq!(
        owned(&projection, "sldprt:assembly:model#5"),
        ["sldprt:assembly:occurrence#7"]
    );
    assert_eq!(projection.links.len(), 1);
    assert_eq!(
        projection.links[0].definition.as_str(),
        "sldprt:assembly:model#5"
    );
    assert_eq!(
        losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkNative).len(),
        1
    );
}

#[test]
fn subassembly_links_reach_the_decoded_native_namespace() {
    let mut decoded = decoded_without_a_model();
    project(&ctx(), &tree())
        .unwrap()
        .apply(&ctx(), &mut decoded)
        .unwrap();
    let links = &decoded.ir.native.0["sldprt"].arenas()["assembly_links"];
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].id(), "sldprt:assembly:link#5");
    let fields = links[0].fields().unwrap();
    assert_eq!(
        fields["definition"],
        cadmpeg_core::json!("sldprt:assembly:model#5")
    );
    assert_eq!(
        fields["document"],
        cadmpeg_core::json!({"path": r"C:\work\Sub.SLDASM", "object": "Default"})
    );
}
