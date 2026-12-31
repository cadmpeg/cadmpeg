// SPDX-License-Identifier: Apache-2.0

use super::{
    ctx, decoded_without_a_model, definition, owned, placed, project_of, reference, tree, IDENTITY,
    ROTATED, SHIFTED_X,
};
use crate::assembly::project;
use crate::loss::SldprtLossCode;
use cadmpeg_ir::ExternalDocument;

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

fn losses_of(projection: &crate::assembly::AssemblyProjection, code: SldprtLossCode) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(projection.losses(), &code.kind())
}

fn assert_link_unread(projection: &crate::assembly::AssemblyProjection, definitions: &str) {
    assert!(projection.links.is_empty());
    assert!(losses_of(projection, SldprtLossCode::AssemblyDocumentLinkNative).is_empty());
    assert_eq!(
        losses_of(projection, SldprtLossCode::AssemblyDocumentLinkUnread),
        [format!(
            "1 component or sub-assembly definition(s) name no readable document path; their document \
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
    let unreferenced = project_of(&reference("4", "5", IDENTITY), &models);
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
    let projection = project_of(&references, &models);
    assert_eq!(projection.links.len(), 1);
    assert_eq!(projection.links[0].id, "sldprt:assembly:link#5");
    assert_eq!(
        losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkNative),
        [
            "1 component or sub-assembly definition(s) keep their document path and configuration only in \
          native.sldprt/assembly_links; neutral storage holds each as an embedded definition: \
          `sldprt:assembly:model#5`."
        ]
    );
}

#[test]
fn the_root_definition_records_no_document_link() {
    let projection = project_of(&reference("4", "8", IDENTITY), "");
    assert!(projection.links.is_empty());
    assert!(losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkNative).is_empty());
    assert!(losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkUnread).is_empty());
}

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
    let projection = project_of(&reference("4", "5", mirrored), &models);
    assert!(placed(&projection, "sldprt:assembly:occurrence#4"));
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
        .apply(
            &ctx(),
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            &mut decoded,
        )
        .unwrap();
    let links = &decoded.ir.native.namespace_any("sldprt").unwrap().arenas()["assembly_links"];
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

#[test]
fn components_without_a_file_path_keep_one_definition_each_model() {
    let models = r#"<swModel id="5" swConfigurationName="Default"/><swModel id="6" swConfigurationName="Default"/>"#;
    let references = [
        reference("4", "5", IDENTITY),
        reference("10", "6", SHIFTED_X),
        reference("11", "6", ROTATED),
    ]
    .concat();
    let projection = project_of(&references, models);
    let prototypes = projection
        .occurrences()
        .iter()
        .map(|occurrence| occurrence.prototype.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(prototypes.len(), 2);
    assert_eq!(
        losses_of(&projection, SldprtLossCode::AssemblyDocumentLinkUnread).len(),
        1
    );
    assert!(losses_of(&projection, SldprtLossCode::AssemblyComponentsExternal).is_empty());
}
