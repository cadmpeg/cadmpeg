// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn a_member_design_without_a_scope_is_held_by_the_nearest_member_that_places_it() {
    const OUTER: &str = "outer.f3d@";
    let definitions = [
        definition(
            "f3d:xref:product-definition#outer.f3d",
            Storage::Embedded,
            &[],
        ),
        definition(
            "f3d:outer.f3d@xref:product-definition#inner.f3d",
            Storage::Embedded,
            &[],
        ),
        definition(
            "f3d:inner.f3d@xref:product-definition#deep.f3d",
            Storage::Embedded,
            &[],
        ),
        definition(
            "f3d:deep.f3d@model:component#c",
            Storage::Embedded,
            &["f3d:deep.f3d@brep:entity#1"],
        ),
    ];
    let placers = crate::design_v11::Placers::new(&definitions);
    let scopes = BTreeMap::from([(String::new(), 0_u8), (OUTER.to_owned(), 0)]);
    assert_eq!(crate::design_v11::host(&scopes, &placers, OUTER), OUTER);
    assert_eq!(
        crate::design_v11::host(&scopes, &placers, "inner.f3d@"),
        OUTER
    );
    assert_eq!(
        crate::design_v11::host(&scopes, &placers, "deep.f3d@"),
        OUTER
    );
    assert_eq!(crate::design_v11::host(&scopes, &placers, "stray.f3d@"), "");
    assert_eq!(
        crate::design_v11::host(&BTreeMap::<String, u8>::new(), &placers, "deep.f3d@"),
        ""
    );

    let scopes = BTreeMap::from([
        (String::new(), (crate::tree::file_root_id(), ())),
        (
            OUTER.to_owned(),
            (
                ProductDefinitionId::mint("f3d:xref:product-definition#outer.f3d").unwrap(),
                (),
            ),
        ),
    ]);
    let spans = crate::design_v11::span(&definitions, &placers, &scopes);
    assert!(spans[OUTER]
        .bodies
        .contains(&BodyId::mint("f3d:deep.f3d@brep:entity#1").unwrap()));
}

/// A member whose definition is stored as a file of its own and has no scope
/// stops the span walk: the root scope spans none of that member's
/// definitions, and their bodies belong to no scope (§5.1).
#[test]
fn a_file_stored_member_without_a_scope_is_spanned_by_no_scope() {
    let file =
        ProductDefinition::root(crate::tree::file_root_id(), ExternalDocument::default()).storage;
    assert!(matches!(file, Storage::File { .. }));
    let definitions = [
        definition("f3d:xref:product-definition#member.f3d", file.clone(), &[]),
        definition(
            "f3d:member.f3d@model:component#part",
            Storage::Embedded,
            &["f3d:member.f3d@brep:entity#1"],
        ),
        definition(
            "f3d:xref:product-definition#loose.f3d",
            Storage::Embedded,
            &[],
        ),
        definition(
            "f3d:loose.f3d@model:component#part",
            Storage::Embedded,
            &["f3d:loose.f3d@brep:entity#1"],
        ),
    ];
    let placers = crate::design_v11::Placers::new(&definitions);
    let scopes = BTreeMap::from([(String::new(), (crate::tree::file_root_id(), ()))]);
    let spans = crate::design_v11::span(&definitions, &placers, &scopes);
    let root = &spans[""];
    assert!(!root
        .bodies
        .contains(&BodyId::mint("f3d:member.f3d@brep:entity#1").unwrap()));
    assert!(root
        .bodies
        .contains(&BodyId::mint("f3d:loose.f3d@brep:entity#1").unwrap()));
    assert_eq!(spans.len(), 1);
}

/// The root component of an archive member folds into the definition that
/// stands for the member, and its scopes keep the id of the component.
#[test]
fn a_feature_of_a_folded_root_component_belongs_to_the_definition_of_its_member() {
    let member = "f3d:xref:product-definition#outer.f3d";
    let part = "f3d:outer.f3d@model:component#part";
    let definitions =
        [member, part].map(|definition_id| definition(definition_id, Storage::Embedded, &[]));
    let owner = |owner| {
        let stream = "f3d:outer.f3d@FusionAssetName[Active]/Design1/BulkStream.dat";
        let mut scope = scope(stream, DesignFeatureKind::Extrude, 10);
        scope.product_owner = Some(owner);
        crate::design_v11::owning_definition(&definitions, &scope)
    };
    let component = |id: &str| {
        crate::records::feature::owner::DesignScopeOwner::Component(
            ProductDefinitionId::mint(id).unwrap(),
        )
    };
    let id = |id: &str| ProductDefinitionId::mint(id).ok();
    assert_eq!(owner(component(part)), id(part));
    assert_eq!(
        owner(component("f3d:outer.f3d@model:component#root")),
        id(member)
    );
    assert_eq!(
        owner(crate::records::feature::owner::DesignScopeOwner::Document),
        id(member)
    );
}
