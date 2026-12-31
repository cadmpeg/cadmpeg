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

#[test]
fn a_six_slot_face_reference_with_two_signatures_keeps_every_component() {
    use super::super::{component_face_reference_at, FaceCarrier};
    use crate::layout::identity_reference_header::MARKER_VALUE;

    let sig_a = [0x2a, 0x81, 0x2c, 1, 7, 0, 0, 0, 0x24, 1, 0xd3, 0x48];
    let sig_b = [0x2b, 0x81, 0x2c, 1, 8, 0, 0, 0, 0x25, 1, 0xd3, 0x48];
    let mut payload = vec![0u8; 68];
    payload[0..2].copy_from_slice(&0x8004u16.to_le_bytes());
    payload[2..6].copy_from_slice(&2u32.to_le_bytes());
    payload[6..8].copy_from_slice(&[0, 0]);
    payload[68 - 12..68 - 8].copy_from_slice(&6u32.to_le_bytes());
    payload[68 - 8..68 - 4].copy_from_slice(&[4, 2, 0, 0]);
    payload.extend_from_slice(&MARKER_VALUE);
    payload.extend_from_slice(&[0, 0]);
    for (instance, sig, local_id) in [
        (0x8130u16, sig_a, 1u32),
        (0x8131, sig_a, 2),
        (0x8132, sig_b, 3),
        (0x8133, sig_b, 4),
        (0x8134, sig_b, 5),
    ] {
        payload.extend_from_slice(&u32::from(instance).to_le_bytes());
        payload.extend_from_slice(&sig);
        payload.extend_from_slice(&local_id.to_le_bytes());
    }
    let (_, components) = component_face_reference_at(&payload, 0, FaceCarrier::Support)
        .expect("five-component face reference");
    assert_eq!(components.len(), 5, "{components:?}");
    assert_eq!(components[4].local_id, Some(5));
}
