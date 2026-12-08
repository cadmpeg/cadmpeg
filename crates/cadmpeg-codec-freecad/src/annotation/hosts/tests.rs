// SPDX-License-Identifier: Apache-2.0
//! The host and frame that each parent link gives an annotation.

use std::collections::BTreeMap;

use super::{Frame, Hosts, On};
use crate::drawing::{LinkTargets, Role};
use crate::native::{
    AnnotationRuntimeType, DrawingRecord, LinkTarget, LinkTargetWire, SemanticAnnotationRecord,
    TechDrawKind,
};

fn target(document: Option<&str>, object: &str) -> Option<LinkTarget> {
    LinkTarget::optional_from_wire(LinkTargetWire {
        document: document.map(str::to_owned),
        document_attribute: document.map(|_| "file".to_owned()),
        object: Some(object.to_owned()),
        subelements: Vec::new(),
    })
    .expect("link")
}

fn drawing(object: &str, kind: TechDrawKind, views: &[&str]) -> DrawingRecord {
    let mut relationships = BTreeMap::new();
    if !views.is_empty() {
        relationships.insert(
            "Views".to_owned(),
            views.iter().map(|view| target(None, view)).collect(),
        );
    }
    DrawingRecord {
        id: format!("drawing:{object}"),
        object: object.to_owned(),
        kind,
        sources: Vec::new(),
        relationships,
        parameters: BTreeMap::new(),
        side_entries: Vec::new(),
    }
}

fn other(kind: &str) -> TechDrawKind {
    TechDrawKind::try_new(kind.to_owned(), Vec::new(), None).expect("kind")
}

fn annotation(
    object: &str,
    kind: AnnotationRuntimeType,
    parent: Option<(&str, Option<LinkTarget>)>,
) -> SemanticAnnotationRecord {
    SemanticAnnotationRecord {
        id: format!("annotation:{object}"),
        object: object.to_owned(),
        kind,
        text: Vec::new(),
        references: parent
            .map(|(name, link)| (name.to_owned(), vec![link]))
            .into_iter()
            .collect(),
        parameters: BTreeMap::new(),
        side_entries: Vec::new(),
    }
}

/// A first parent link to a missing object, to a template, or to an object
/// in another document is read as no link: the annotation lies on the page
/// that lists it, in the frame of that page, and the link stays a native
/// option. An absent link is stated by the placement.
#[test]
fn an_unresolved_parent_link_is_not_read_by_the_placement() {
    use AnnotationRuntimeType as Kind;

    let cases = [
        ("Missing", Some(target(None, "Gone"))),
        ("Templated", Some(target(None, "Template"))),
        ("Elsewhere", Some(target(Some("Other.FCStd"), "View"))),
        ("Unlinked", None),
    ];
    let mut annotations = Vec::new();
    for (name, link) in &cases {
        let parent = |property| link.clone().map(|link| (property, link));
        annotations.push(annotation(
            &format!("Dimension{name}"),
            Kind::DrawViewDimension,
            parent("References2D"),
        ));
        annotations.push(annotation(
            &format!("Note{name}"),
            Kind::DrawRichAnno,
            parent("AnnoParent"),
        ));
        annotations.push(annotation(
            &format!("Symbol{name}"),
            Kind::DrawViewSymbol,
            parent("Owner"),
        ));
    }
    let listed = annotations
        .iter()
        .map(|record| record.object.as_str())
        .chain(["View"])
        .collect::<Vec<_>>();
    let page = TechDrawKind::try_new(
        "TechDraw::DrawPage".to_owned(),
        listed.iter().map(|object| (*object).to_owned()).collect(),
        Some("Template".to_owned()),
    )
    .expect("page");
    let drawings = [
        drawing("Page", page, &listed),
        drawing("Template", other("TechDraw::DrawSVGTemplate"), &[]),
        drawing("View", other("TechDraw::DrawViewPart"), &[]),
    ];
    let targets = LinkTargets::new(&drawings).expect("targets");
    let hosts = Hosts::new(&drawings, &annotations, &targets);
    let page = targets.id("Page").expect("page id");
    for (name, link) in &cases {
        let unresolved = link.is_some();
        for kind in ["Dimension", "Note", "Symbol"] {
            let object = format!("{kind}{name}");
            let host = hosts.of(&object).expect("host");
            assert!(
                matches!(
                    &host.on,
                    On::Drawing { id, role: Role::Sheet } if id == page
                ),
                "{object}"
            );
            assert_eq!(host.reads_link, !unresolved, "{object}");
            let frame = if kind == "Dimension" || unresolved {
                Frame::Listing
            } else {
                Frame::Host
            };
            assert_eq!(host.frame, frame, "{object}");
        }
    }
}
