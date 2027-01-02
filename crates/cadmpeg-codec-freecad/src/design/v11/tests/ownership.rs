// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::native::{
    LinkTarget, LinkTargetWire, ObjectRecord, PropertyBody, PropertyRecord, RetainedXml,
};
use crate::property_type::PropertyFamily;

#[test]
fn a_definition_outside_the_root_span_assigns_no_component() {
    let body = object("Body", "PartDesign::Body");
    let pad = object("Pad", "PartDesign::Pad");
    let mut feature = Feature::new(
        FeatureId::mint("fcstd:design:feature#Pad").expect("feature"),
        FeatureDefinition::new(FeatureOperation::native(cadmpeg_ir::codec_name!(
            "fcstd:PartDesign::Pad"
        ))),
    );
    feature.native_ref = native_record_id(pad.id().clone());
    let root =
        ProductDefinitionId::mint("fcstd:model:product_definition#document:root").expect("root");
    let child = ProductDefinitionId::mint("fcstd:model:product_definition#child:definition")
        .expect("child");
    let outside = ProductDefinitionId::mint("fcstd:model:product_definition#outside:definition")
        .expect("outside");
    let occurrence = OccurrenceId::mint("fcstd:model:occurrence#child").expect("occurrence");
    let mut ir = CadIr::empty();
    let mut root_definition = ProductDefinition::new(
        root.clone(),
        Storage::File {
            document: ExternalDocument::document_id("document"),
            source: None,
        },
    );
    root_definition.occurrences.push(occurrence.clone());
    ir.model.product_definitions.push(root_definition);
    ir.model
        .product_definitions
        .push(ProductDefinition::new(child.clone(), Storage::Embedded));
    ir.model
        .occurrences
        .push(Occurrence::new(occurrence, child.clone(), None));
    let mut external = ProductDefinition::new(
        outside.clone(),
        Storage::External(ExternalDocument::path("other.FCStd")),
    );
    external.native_ref = native_record_id(body.id().clone());
    ir.model.product_definitions.push(external);
    let span = ir.spanned_definitions(&root);
    assert!(span.len() > 1 && span.contains(child.as_str()), "{span:?}");
    assert!(!span.contains(outside.as_str()), "{span:?}");
    let objects = [body.clone(), pad.clone()];
    let properties = [group(body.id(), pad.id())];
    let mut features = [feature];
    let mut losses = Vec::new();
    super::super::ownership::assign(
        &mut features,
        &objects,
        &properties,
        &[],
        &ir.model.product_definitions,
        &span,
        &mut losses,
    );
    assert!(
        features[0].component.is_none(),
        "{:?}",
        features[0].component
    );
}

fn object(name: &str, type_name: &str) -> ObjectRecord {
    ObjectRecord {
        identity: crate::native::object_identity::ObjectIdentity::from_name(name.to_owned()),
        type_name: type_name.to_owned(),
        persistent_id: None,
        view_type: None,
        attributes: BTreeMap::new(),
        dependencies: Vec::new(),
        dependency_allow_partial: None,
        order: 0,
        data: None,
    }
}

fn group(owner: &str, member: &str) -> PropertyRecord {
    PropertyRecord {
        id: format!("fcstd:native:property#{owner}:Group"),
        owner: owner.to_owned(),
        name: "Group".to_owned(),
        type_name: "App::PropertyLinkList".to_owned(),
        family: PropertyFamily::Unknown,
        status: None,
        order: 0,
        body: PropertyBody::Persisted {
            values: Vec::new(),
            links: vec![LinkTarget::optional_from_wire(LinkTargetWire {
                document: None,
                document_attribute: None,
                object: Some(member.to_owned()),
                subelements: Vec::new(),
            })
            .expect("link")],
            side_entries: Vec::new(),
            dynamic: None,
        },
        xml: RetainedXml::from_text("<Property/>".to_owned(), 0).expect("xml"),
    }
}
