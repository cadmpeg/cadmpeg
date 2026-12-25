//! Surface-selection and component-path tests.

#[test]
fn a_selection_two_objects_claim_belongs_to_the_object_that_contains_it() {
    let selection =
        |feature: &str, offset: u64, ordinal: u32| crate::records::FeatureInputSurfaceSelection {
            id: format!("synthetic:test:id#selection-{offset}"),
            parent: "synthetic:test:id#lane".into(),
            ordinal,
            offset,
            selector: 0,
            kind: crate::records::FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: format!("synthetic:test:id#name-{feature}"),
            feature_ref: format!("synthetic:test:id#{feature}"),
            producer_feature_refs: Vec::new(),
            terminal_feature_ref: None,
            components: Vec::new(),
        };
    let kept = crate::resolved_features::selections::owned_by_containing_object(
        vec![
            selection("first", 150, 0),
            selection("second", 150, 1),
            selection("second", 250, 2),
        ],
        &[100..200, 200..300, 200..300],
    );
    assert_eq!(
        kept.iter()
            .map(|selection| (
                selection.feature_ref.as_str(),
                selection.offset,
                selection.ordinal
            ))
            .collect::<Vec<_>>(),
        [
            ("synthetic:test:id#first", 150, 0),
            ("synthetic:test:id#second", 250, 1)
        ]
    );
}
