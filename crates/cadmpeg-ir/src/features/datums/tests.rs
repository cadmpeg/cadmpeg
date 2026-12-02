use super::{DatumAxis, DatumAxisDraft};
use crate::design::construction::{
    AnyConstruction, Construction, ConstructionInput, InputReference,
};
use crate::design::dimension::Dimension;
use crate::design::options::NativeOption;
use crate::math::{Point3, Vector3};
use crate::members::DistinctMembers;
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities, TextReplacements};
use crate::units::{FeatureDirection3, FinitePoint3};
use crate::{
    design::ids::ParameterId,
    features::{FeatureContent, FeatureOperation, UnresolvedFamily},
};
use cadmpeg_core::serde_erase::json;

mod validation;

fn origin() -> FinitePoint3 {
    FinitePoint3::new(Point3::new(10.0, 20.0, 30.0)).unwrap()
}
fn direction() -> FeatureDirection3 {
    FeatureDirection3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap()
}

#[test]
fn datum_axis_partial_states_have_one_checked_wire_spelling() {
    let input = ConstructionInput {
        role: None,
        reference: Some(InputReference::Built(Box::new(AnyConstruction::Point(
            Construction {
                resolved: Some(origin()),
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved_in: std::collections::BTreeMap::new(),
            },
        )))),
        value: None,
        reversed: None,
    };
    let option = std::collections::BTreeMap::from([(
        crate::codec_name!("f3d:ref_type"),
        NativeOption::Integer(Dimension::Literal(19)),
    )]);
    for draft in [
        DatumAxisDraft {
            origin: Some(origin()),
            direction: Some(direction()),
            ..Default::default()
        },
        DatumAxisDraft {
            origin: Some(origin()),
            ..Default::default()
        },
        DatumAxisDraft {
            direction: Some(direction()),
            ..Default::default()
        },
        DatumAxisDraft {
            inputs: vec![input],
            ..Default::default()
        },
        DatumAxisDraft {
            native_options: option,
            ..Default::default()
        },
    ] {
        let axis = DatumAxis::try_from(draft).unwrap();
        let text = json::to_string(&axis).unwrap();
        let back: DatumAxis = serde_json::from_str(&text).unwrap();
        assert_eq!(back, axis);
        assert_eq!(json::to_string(&back).unwrap(), text);
    }
    assert!(DatumAxis::try_from(DatumAxisDraft::default()).is_err());
    assert!(matches!(
        DatumAxisDraft::default().into_operation().unwrap(),
        FeatureOperation::Unresolved {
            family: UnresolvedFamily::DatumAxis
        }
    ));
    assert!(serde_json::from_str::<DatumAxis>(
        r#"{"inputs":[],"native_options":{},"source_settings":{}}"#
    )
    .is_err());
    assert!(serde_json::from_str::<DatumAxis>(r#"{"origin":null,"direction":{"x":0,"y":0,"z":1},"inputs":[],"native_options":{},"source_settings":{}}"#).is_err());
}

#[test]
fn datum_axis_walks_bound_dimensions_and_preserves_colliding_option_literals() {
    let source = "test:model:parameter#one";
    let target = "test:placed:parameter#one";
    let replacements = std::collections::BTreeMap::from([(source.to_owned(), target.to_owned())]);
    let replacements = TextReplacements::build(replacements.iter()).unwrap();
    let options = std::collections::BTreeMap::from([
        (
            crate::design::names::CodecName::try_from(source.to_owned()).unwrap(),
            NativeOption::Text(Dimension::Literal(
                cadmpeg_core::text::NonBlankString::new(source).unwrap(),
            )),
        ),
        (
            crate::design::names::CodecName::try_from(target.to_owned()).unwrap(),
            NativeOption::Real(Dimension::Negated(ParameterId::mint(source).unwrap())),
        ),
    ]);
    let axis = DatumAxis::try_from(DatumAxisDraft {
        native_options: options,
        ..Default::default()
    })
    .unwrap();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut seen = Vec::new();
    axis.visit_identity_references(&ctx, &mut |identity| {
        seen.push(identity.to_owned());
        Ok(())
    })
    .unwrap();
    assert_eq!(seen, [source]);
    let mut map =
        IdentityMap::new(|identity: &str| Ok(identity.replace("test:model:", "test:placed:")))
            .with_text_replacements(&replacements);
    let rewritten = axis.rewrite_identities(&ctx, &mut map).unwrap();
    map.finish().unwrap();
    assert_eq!(rewritten.native_options().len(), 2);
    assert!(
        matches!(&rewritten.native_options()[source], NativeOption::Text(Dimension::Literal(text)) if text.as_str() == source)
    );
    assert!(
        matches!(&rewritten.native_options()[target], NativeOption::Real(Dimension::Negated(parameter)) if parameter.as_str() == target)
    );
}

fn feature(operation: FeatureOperation, ordinal: u64) -> crate::features::Feature {
    crate::features::Feature {
        product_definition: None,
        id: format!("test:model:feature#{ordinal}").try_into().unwrap(),
        ordinal,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            crate::features::FeatureDefinition::Operation(operation),
        ),
        native_ref: None,
    }
}

#[test]
fn axis_source_literals_preserve_both_collision_keys_while_other_feature_maps_keep_identity_behavior(
) {
    let source = "test:model:feature#1";
    let destination = "test:placed:feature#1";
    let mut axis = feature(FeatureOperation::datum_axis(origin(), direction()), 1);
    axis.source_properties = std::collections::BTreeMap::from([
        (
            cadmpeg_core::text::NonBlankString::new(source).unwrap(),
            source.into(),
        ),
        (
            cadmpeg_core::text::NonBlankString::new(destination).unwrap(),
            destination.into(),
        ),
    ]);
    axis.name = Some(source.into());
    axis.source_tag = Some(source.into());
    axis.source_text = Some(source.into());
    axis.source_content
        .0
        .push(crate::features::FeatureSourceContent::Text(source.into()));
    let mut other = feature(
        FeatureOperation::DatumPoint {
            position: origin(),
            construction: None,
        },
        2,
    );
    other
        .source_properties
        .insert(cadmpeg_core::nonblank_literal!("profile"), source.into());
    let replacements =
        std::collections::BTreeMap::from([(source.to_owned(), destination.to_owned())]);
    let replacements = TextReplacements::build(replacements.iter()).unwrap();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut map = IdentityMap::new(|id: &str| Ok(id.replace("test:model:", "test:placed:")))
        .with_text_replacements(&replacements);
    let axis = axis.rewrite_identities(&ctx, &mut map).unwrap();
    let other = other.rewrite_identities(&ctx, &mut map).unwrap();
    map.finish().unwrap();
    assert_eq!(axis.id.as_str(), destination);
    assert_eq!(axis.source_properties.len(), 2);
    assert_eq!(
        axis.source_properties[&cadmpeg_core::text::NonBlankString::new(source).unwrap()],
        source
    );
    assert_eq!(axis.name.as_deref(), Some(source));
    assert_eq!(axis.source_tag.as_deref(), Some(source));
    assert_eq!(axis.source_text.as_deref(), Some(source));
    assert!(
        matches!(&axis.source_content.0[0],crate::features::FeatureSourceContent::Text(text) if text==source)
    );
    assert_eq!(
        other.source_properties[&cadmpeg_core::nonblank_literal!("profile")],
        destination
    );
}
