// SPDX-License-Identifier: Apache-2.0
//! Design-history unit tests over synthesized `FCStd` archives.

mod axis_lines;
pub(crate) mod booleans_patterns;
mod clones;
pub(crate) mod conic_angles;
pub(crate) mod construction;
mod construction_flags;
mod draft_objects;
mod first_feature;
mod history;
pub(crate) mod holes_extrude;
mod legacy_picks;
mod ordering;
mod part_extrusion_direction;
mod pocket_direction;
pub(crate) mod primitives;
mod profile_operands;
mod property_bags;
mod resource_admission;
mod revolution;
mod sketch_helpers;
pub(crate) mod sketches;
mod taper;

#[test]
fn singular_reference_link_keeps_one_selector_and_rejects_two() {
    let property = |subelements: Vec<String>| {
        let link = crate::native::LinkTarget::optional_from_wire(crate::native::LinkTargetWire {
            document: None,
            document_attribute: None,
            object: Some("source".into()),
            subelements,
        })
        .expect("valid link");
        crate::native::PropertyRecord {
            id: "reference".into(),
            owner: "owner".into(),
            name: "ReferenceAxis".into(),
            type_name: "App::PropertyLinkSub".into(),
            family: crate::native::PropertyFamily::Unknown,
            status: None,
            body: crate::native::PropertyBody::Persisted {
                values: Vec::new(),
                links: vec![link],
                side_entries: Vec::new(),
                dynamic: None,
            },
            order: 0,
            xml: crate::native::RetainedXml::from_text("<Property/>".into(), 0)
                .expect("valid XML span"),
        }
    };
    let one = property(vec!["Edge1".into()]);
    assert!(matches!(
        super::singular_reference_link(&one),
        Some((_, Some("Edge1")))
    ));
    let two = property(vec!["Edge1 Edge2".into()]);
    assert!(super::singular_reference_link(&two).is_none());
}

#[test]
fn a_sketch_placement_of_another_runtime_type_leaves_the_frame_unresolved() {
    let property = crate::native::PropertyRecord {
        id: "placement-property".into(),
        owner: "sketch".into(),
        name: "Placement".into(),
        type_name: "App::PropertyString".into(),
        family: crate::native::PropertyFamily::Unknown,
        status: None,
        body: crate::native::PropertyBody::Transient,
        order: 0,
        xml: crate::native::RetainedXml::from_text("<Property/>".into(), 0)
            .expect("valid XML span"),
    };
    assert!(super::sketch_frame(&[&property]).is_none());
    assert!(super::sketch_frame(&[]).is_some());
}

#[test]
fn external_geometry_keys_require_one_selector_per_link() {
    for selectors in [vec![], vec!["Edge1".to_owned(), "Edge2".to_owned()]] {
        let reference =
            crate::native::LinkTarget::optional_from_wire(crate::native::LinkTargetWire {
                document: None,
                document_attribute: None,
                object: Some("Source".into()),
                subelements: selectors,
            })
            .unwrap()
            .unwrap();
        assert!(super::external_link_key(&reference).is_err());
    }
    for selector in ["Edge1", "Edge2", ""] {
        let reference =
            crate::native::LinkTarget::optional_from_wire(crate::native::LinkTargetWire {
                document: None,
                document_attribute: None,
                object: Some("Source".into()),
                subelements: vec![selector.to_owned()],
            })
            .unwrap()
            .unwrap();
        assert_eq!(
            super::external_link_key(&reference).unwrap(),
            Some(format!("Source.{selector}"))
        );
    }
}
