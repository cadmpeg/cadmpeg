// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn a_member_design_without_a_scope_is_held_by_the_nearest_member_that_places_it() {
    const OUTER: &str = "outer.f3d@";
    let mut definitions = [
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
    let mut occurrences = Vec::new();
    for index in 0..definitions.len() - 1 {
        let id =
            cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#member-{index}"))
                .unwrap();
        definitions[index].occurrences.push(id.clone());
        occurrences.push(cadmpeg_ir::products::Occurrence::new(
            id,
            definitions[index + 1].id.clone(),
            None,
        ));
    }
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
        (
            String::new(),
            (
                crate::tree::file_root_id(),
                crate::design_v11::timeline::Projected::default(),
            ),
        ),
        (
            OUTER.to_owned(),
            (
                ProductDefinitionId::mint("f3d:xref:product-definition#outer.f3d").unwrap(),
                crate::design_v11::timeline::Projected::default(),
            ),
        ),
    ]);
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.product_definitions.extend(definitions);
    ir.model.occurrences.extend(occurrences);
    let spans = crate::design_v11::span(&mut ir, &scopes);
    assert!(spans[OUTER]
        .bodies
        .contains(&BodyId::mint("f3d:deep.f3d@brep:entity#1").unwrap()));
}

#[test]
fn a_group_scope_excludes_unreachable_member_bodies() {
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
    let member = "f3d:xref:product-definition#member.f3d";
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.product_definitions = vec![
        definition(member, Storage::Embedded, &[]),
        definition(
            "f3d:member.f3d@model:component#part",
            Storage::Embedded,
            &["f3d:member.f3d@brep:entity#1"],
        ),
    ];
    let feature = Feature {
        id: FeatureId::mint("f3d:member.f3d@model:feature#sketch").unwrap(),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::unresolved(OperationFamily::Sketch),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
        unstated: None,
    };
    let mut projected = super::super::timeline::Projected::default();
    crate::test_support::with_decode_context(|ctx| {
        super::super::sketch::hold(
            ctx,
            "member.f3d@",
            vec![feature],
            &[],
            &HashMap::default(),
            &mut projected,
            &mut Vec::new(),
        )
    })
    .unwrap();
    let scopes = BTreeMap::from([(
        "member.f3d@".to_owned(),
        (ProductDefinitionId::mint(member).unwrap(), projected),
    )]);
    let mut losses = Vec::new();
    let mut spans = super::super::span(&mut ir, &scopes);
    super::super::restrict_group_spans(&ir, &HashMap::new(), &scopes, &mut spans, &mut losses);
    assert_eq!(scopes.len(), 1);
    assert!(spans["member.f3d@"].bodies.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::DesignScopeBodyUnspanned.kind()
    );
    assert_eq!(ir.model.product_definitions[1].bodies.len(), 1);
}

#[test]
fn a_group_scope_with_its_own_bodies_is_retained() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let root = crate::tree::file_root_id();
    ir.model.product_definitions = vec![definition(
        root.as_str(),
        Storage::Embedded,
        &["f3d:brep:entity#1"],
    )];
    let mut projected = super::super::timeline::Projected::default();
    crate::test_support::with_decode_context(|ctx| {
        super::super::sketch::hold(
            ctx,
            "",
            Vec::new(),
            &[],
            &HashMap::default(),
            &mut projected,
            &mut Vec::new(),
        )
    })
    .unwrap();
    let scopes = BTreeMap::from([(String::new(), (root, projected))]);
    let mut losses = Vec::new();
    let mut spans = super::super::span(&mut ir, &scopes);
    super::super::restrict_group_spans(&ir, &HashMap::new(), &scopes, &mut spans, &mut losses);
    assert_eq!(scopes.len(), 1);
    assert!(losses.is_empty());
    assert!(spans[""]
        .bodies
        .contains(&BodyId::mint("f3d:brep:entity#1").unwrap()));
}

#[test]
fn a_root_group_excludes_unplaced_member_bodies() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let root = crate::tree::file_root_id();
    ir.model.product_definitions = vec![
        definition(root.as_str(), Storage::Embedded, &[]),
        definition(
            "f3d:member.f3d@model:component#part",
            Storage::Embedded,
            &["f3d:member.f3d@brep:entity#1"],
        ),
    ];
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
    let feature = Feature {
        id: FeatureId::mint("f3d:model:feature#sketch").unwrap(),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::unresolved(OperationFamily::Sketch),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
        unstated: None,
    };
    let mut projected = super::super::timeline::Projected::default();
    crate::test_support::with_decode_context(|ctx| {
        super::super::sketch::hold(
            ctx,
            "",
            vec![feature],
            &[],
            &HashMap::default(),
            &mut projected,
            &mut Vec::new(),
        )
    })
    .unwrap();
    let scopes = BTreeMap::from([(String::new(), (root, projected))]);
    let mut spans = super::super::span(&mut ir, &scopes);
    let mut losses = Vec::new();
    super::super::restrict_group_spans(&ir, &HashMap::new(), &scopes, &mut spans, &mut losses);
    assert!(spans[""].bodies.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::DesignScopeBodyUnspanned.kind()
    );
    assert_eq!(ir.model.product_definitions[1].bodies.len(), 1);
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
