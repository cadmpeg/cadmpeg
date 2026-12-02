use super::*;
use cadmpeg_core::serde_erase::json;

#[test]
fn datum_axis_option_keys_have_one_classification_and_distinct_literals_survive() {
    let key = crate::codec_name!("test:model:parameter#one");
    let other = crate::codec_name!("test:placed:parameter#one");
    for equal_values in [false, true] {
        let draft = DatumAxisDraft {
            native_options: std::collections::BTreeMap::from([(
                key.clone(),
                NativeOption::Integer(Dimension::Literal(1)),
            )]),
            source_settings: std::collections::BTreeMap::from([(
                key.clone(),
                NativeOption::Integer(Dimension::Literal(if equal_values { 1 } else { 2 })),
            )]),
            ..Default::default()
        };
        assert!(draft.clone().into_operation().is_err());
        assert!(DatumAxis::try_from(draft).is_err());
    }
    let error = serde_json::from_str::<DatumAxis>(r#"{"inputs":[],"native_options":{"test:one":{"kind":"integer","value":{"kind":"literal","value":1}}},"source_settings":{"test:one":{"kind":"integer","value":{"kind":"literal","value":2}}}}"#).unwrap_err();
    assert!(error.to_string().contains("one classification"));
    let axis = DatumAxis::try_from(DatumAxisDraft {
        native_options: std::collections::BTreeMap::from([(
            key,
            NativeOption::Integer(Dimension::Literal(1)),
        )]),
        source_settings: std::collections::BTreeMap::from([(
            other,
            NativeOption::Integer(Dimension::Literal(2)),
        )]),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(axis.native_options().len(), 1);
    assert_eq!(axis.source_settings().len(), 1);
    let axis: DatumAxis = serde_json::from_str(&json::to_string(&axis).unwrap()).unwrap();
    let replacements = std::collections::BTreeMap::from([(
        "test:model:parameter#one".to_owned(),
        "test:placed:parameter#one".to_owned(),
    )]);
    let replacements = TextReplacements::build(replacements.iter()).unwrap();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut map = IdentityMap::new(|id: &str| Ok(id.replace("test:model:", "test:placed:")))
        .with_text_replacements(&replacements);
    let axis = axis.rewrite_identities(&ctx, &mut map).unwrap();
    map.finish().unwrap();
    assert!(axis
        .native_options()
        .contains_key("test:model:parameter#one"));
    assert!(axis
        .source_settings()
        .contains_key("test:placed:parameter#one"));
}
