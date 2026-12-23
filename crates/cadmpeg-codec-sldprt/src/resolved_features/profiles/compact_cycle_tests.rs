// SPDX-License-Identifier: Apache-2.0

#[test]
fn compact_cycle_projection_orders_closed_cycle() {
    let (history, mut lane, feature) =
        super::detached_legacy_sketch_tests::compact_profile_projection_fixture();
    lane.native_payload.extend(b"moSketchRegion_c");
    lane.native_payload.extend(0x8060u16.to_le_bytes());
    lane.native_payload.extend(4u16.to_le_bytes());
    // These paired region and chain addresses form four edges in a closed cycle.
    for address in [2u16, 1, 4, 3] {
        lane.native_payload.extend(0x80e1u16.to_le_bytes());
        lane.native_payload.extend(address.to_le_bytes());
        lane.native_payload.extend([0xff; 4]);
        lane.native_payload.extend([0; 4]);
    }
    lane.classes.push(crate::records::FeatureInputClass {
        id: "line-class".into(),
        parent: lane.id.clone(),
        ordinal: 0,
        offset: 0,
        name: "sgLineHandle".into(),
    });
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &lane.native_payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut features = [feature];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let mut losses = Vec::new();
    super::project_compact_sketch_profiles(
        &ctx,
        &mut features,
        &mut sketches,
        &mut entities,
        std::slice::from_ref(&history),
        std::slice::from_ref(&lane),
        &mut losses,
    )
    .unwrap();
    let expected = (features, sketches, entities, losses);
    assert_eq!(expected.1.len(), 1);
    assert_eq!(expected.2.len(), 4);
    assert_eq!(expected.1[0].profiles[0].len(), 4);
    assert!(expected.3.is_empty());
    assert_eq!(
        expected.1[0].profiles[0]
            .iter()
            .map(|use_| use_.entity.as_str())
            .collect::<Vec<_>>(),
        [
            "sldprt:model:sketch-entity#compact:1:30:0",
            "sldprt:model:sketch-entity#compact:1:30:3",
            "sldprt:model:sketch-entity#compact:1:30:2",
            "sldprt:model:sketch-entity#compact:1:30:1",
        ]
    );
}

#[test]
fn compact_cycle_projection_keeps_a_crossing_profile_and_notes_it() {
    let (history, mut lane, feature) =
        super::detached_legacy_sketch_tests::compact_profile_projection_fixture();
    lane.native_payload.extend(b"moSketchRegion_c");
    lane.native_payload.extend(0x8060u16.to_le_bytes());
    lane.native_payload.extend(4u16.to_le_bytes());
    for address in [2u16, 1, 4, 3] {
        lane.native_payload.extend(0x80e1u16.to_le_bytes());
        lane.native_payload.extend(address.to_le_bytes());
        lane.native_payload.extend([0xff; 4]);
        lane.native_payload.extend([0; 4]);
    }
    lane.classes.push(crate::records::FeatureInputClass {
        id: "line-class".into(),
        parent: lane.id.clone(),
        ordinal: 0,
        offset: 0,
        name: "sgLineHandle".into(),
    });
    for (marker, coordinates) in lane.sketch_entities.iter_mut().zip([
        [0.0, 0.0],
        [0.007, 0.011],
        [0.0, 0.011],
        [0.007, 0.0],
    ]) {
        marker.coordinates_m = Some(cadmpeg_ir::units::FiniteVector::new(coordinates).unwrap());
    }
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &lane.native_payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut features = [feature];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let mut losses = Vec::new();
    super::project_compact_sketch_profiles(
        &ctx,
        &mut features,
        &mut sketches,
        &mut entities,
        std::slice::from_ref(&history),
        std::slice::from_ref(&lane),
        &mut losses,
    )
    .unwrap();
    let expected = (features, sketches, entities, losses);
    assert_eq!(expected.1.len(), 1);
    assert_eq!(expected.2.len(), 4);
    // The record states the segments and their join order; the crossing is a
    // property of the stored coordinates, so the profile is kept with a note.
    assert_eq!(expected.1[0].profiles.len(), 1);
    assert_eq!(expected.1[0].profiles[0].len(), 4);
    assert_eq!(expected.3.len(), 1);
    assert_eq!(
        expected.3[0].code,
        crate::loss::SldprtLossCode::SketchProfileCrossingKept.kind()
    );
}

/// DI-112: a crossing charge names the sketch the document keeps. The reading
/// that replaces a sketch clears the notes that name it, so a crossing loop of
/// a replaced reading is not reported.
#[test]
fn a_replaced_sketch_takes_its_crossing_charge_with_it() {
    let compact =
        cadmpeg_ir::design::ids::SketchId::mint("sldprt:model:sketch#compact:1:30").unwrap();
    let marker =
        cadmpeg_ir::design::ids::SketchId::mint("sldprt:model:sketch#markers:1:30").unwrap();
    let crossing = |sketch: &cadmpeg_ir::design::ids::SketchId| {
        crate::loss::SldprtLossCode::SketchProfileCrossingKept.note(format!(
            "Sketch {sketch} profile crosses itself and is kept"
        ))
    };
    let mut losses = vec![crossing(&compact), crossing(&marker)];
    super::forget_sketch_notes(&mut losses, &compact);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains(marker.as_str()));
}

/// A sketch id that is the prefix of another id: forgetting the shorter one
/// keeps the charge of the longer, which is another sketch of the document.
#[test]
fn a_replaced_sketch_keeps_the_charges_of_a_sketch_whose_id_extends_its_own() {
    let shorter =
        cadmpeg_ir::design::ids::SketchId::mint("sldprt:model:sketch#compact:1:3").unwrap();
    let longer =
        cadmpeg_ir::design::ids::SketchId::mint("sldprt:model:sketch#compact:1:30").unwrap();
    let crossing = |sketch: &cadmpeg_ir::design::ids::SketchId| {
        crate::loss::SldprtLossCode::SketchProfileCrossingKept.note(format!(
            "Sketch {sketch} profile crosses itself and is kept"
        ))
    };
    let mut losses = vec![crossing(&shorter), crossing(&longer)];
    super::forget_sketch_notes(&mut losses, &shorter);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].message, crossing(&longer).message);
}

/// Every charge that names the replaced sketch goes, not the crossing charge
/// alone.
#[test]
fn a_replaced_sketch_takes_every_charge_that_names_it() {
    let sketch =
        cadmpeg_ir::design::ids::SketchId::mint("sldprt:model:sketch#compact:1:30").unwrap();
    let mut losses = vec![
        crate::loss::SldprtLossCode::SketchPlaneBindingAssumed.note(format!(
            "Sketch {sketch} takes the plane of the face it lies on"
        )),
        crate::loss::SldprtLossCode::SketchCurveRecordUnread.note(format!(
            "Sketch {sketch} holds a curve record that reads no curve"
        )),
    ];
    super::forget_sketch_notes(&mut losses, &sketch);
    assert!(losses.is_empty(), "{losses:?}");
}

/// The notes that name a replaced sketch before a colon go with it, and a note
/// that names only a record of the sketch keeps the identity of that record.
#[test]
fn a_replaced_sketch_takes_a_charge_that_names_it_before_a_colon() {
    let sketch =
        cadmpeg_ir::design::ids::SketchId::mint("sldprt:model:sketch#markers:1:30").unwrap();
    let mut losses = vec![
        crate::loss::SldprtLossCode::SketchMarkerRecordUnread.note(format!(
            "sketch {sketch}: marker sldprt:model:marker#7, which the marker layouts skip, \
             gives no entity: its record states no point"
        )),
        crate::loss::SldprtLossCode::SketchArcRecordConflict.note(format!(
            "the record of {sketch}:entity:3 states an arc where its marker reading gives a line"
        )),
    ];
    super::forget_sketch_notes(&mut losses, &sketch);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        crate::loss::SldprtLossCode::SketchArcRecordConflict.kind()
    );
}

#[test]
fn compact_cycle_projection_admits_a_simple_closed_trapezoid() {
    let (history, mut lane, feature) =
        super::detached_legacy_sketch_tests::compact_profile_projection_fixture();
    lane.native_payload.extend(b"moSketchRegion_c");
    lane.native_payload.extend(0x8060u16.to_le_bytes());
    lane.native_payload.extend(4u16.to_le_bytes());
    for address in [2u16, 1, 4, 3] {
        lane.native_payload.extend(0x80e1u16.to_le_bytes());
        lane.native_payload.extend(address.to_le_bytes());
        lane.native_payload.extend([0xff; 4]);
        lane.native_payload.extend([0; 4]);
    }
    lane.classes.push(crate::records::FeatureInputClass {
        id: "line-class".into(),
        parent: lane.id.clone(),
        ordinal: 0,
        offset: 0,
        name: "sgLineHandle".into(),
    });
    for (marker, coordinates) in lane.sketch_entities.iter_mut().zip([
        [0.0, 0.0],
        [0.009, 0.0],
        [0.006, 0.013],
        [0.002, 0.013],
    ]) {
        marker.coordinates_m = Some(cadmpeg_ir::units::FiniteVector::new(coordinates).unwrap());
    }
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &lane.native_payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut features = [feature];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let mut losses = Vec::new();
    super::project_compact_sketch_profiles(
        &ctx,
        &mut features,
        &mut sketches,
        &mut entities,
        std::slice::from_ref(&history),
        std::slice::from_ref(&lane),
        &mut losses,
    )
    .unwrap();
    let expected = (features, sketches, entities, losses);
    assert_eq!(expected.1.len(), 1);
    assert_eq!(expected.2.len(), 4);
    assert_eq!(expected.1[0].profiles.len(), 1);
    assert_eq!(expected.1[0].profiles[0].len(), 4);
    assert!(expected.3.is_empty());
}

#[test]
fn compact_cycle_projection_uses_rectangle_fallback_for_incomplete_lines() {
    let (history, mut lane, feature) =
        super::detached_legacy_sketch_tests::compact_profile_projection_fixture();
    lane.native_payload.extend(b"moSketchRegion_c");
    lane.native_payload.extend(0x8060u16.to_le_bytes());
    lane.native_payload.extend(4u16.to_le_bytes());
    for address in [2u16, 1, 3, 4] {
        lane.native_payload.extend(0x80e1u16.to_le_bytes());
        lane.native_payload.extend(address.to_le_bytes());
        lane.native_payload.extend([0xff; 4]);
        lane.native_payload.extend([0; 4]);
    }
    lane.classes.push(crate::records::FeatureInputClass {
        id: "line-class".into(),
        parent: lane.id.clone(),
        ordinal: 0,
        offset: 0,
        name: "sgLineHandle".into(),
    });
    for (marker, coordinates) in lane.sketch_entities.iter_mut().zip([
        [0.0, 0.0],
        [0.007, 0.011],
        [0.0, 0.011],
        [0.007, 0.0],
    ]) {
        marker.coordinates_m = Some(cadmpeg_ir::units::FiniteVector::new(coordinates).unwrap());
    }
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &lane.native_payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut features = [feature];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let mut losses = Vec::new();
    super::project_compact_sketch_profiles(
        &ctx,
        &mut features,
        &mut sketches,
        &mut entities,
        std::slice::from_ref(&history),
        std::slice::from_ref(&lane),
        &mut losses,
    )
    .unwrap();
    let expected = (features, sketches, entities, losses);
    assert_eq!(expected.1.len(), 1);
    assert_eq!(expected.2.len(), 4);
    assert_eq!(expected.1[0].profiles.len(), 1);
    assert_eq!(expected.1[0].profiles[0].len(), 4);
    assert!(expected.3.is_empty());
    assert_eq!(
        expected.1[0].profiles[0]
            .iter()
            .map(|use_| use_.entity.as_str())
            .collect::<Vec<_>>(),
        [
            "sldprt:model:sketch-entity#compact:1:30:0",
            "sldprt:model:sketch-entity#compact:1:30:1",
            "sldprt:model:sketch-entity#compact:1:30:2",
            "sldprt:model:sketch-entity#compact:1:30:3",
        ]
    );
}

/// The configuration pass reads the compact records again after the main
/// pass replaced the sketch they gave with the one read from the feature's
/// marker records. It binds that sketch and leaves no compact sketch beside
/// it.
#[test]
fn the_configuration_pass_reads_no_compact_sketch_beside_its_marker_sketch() {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{Sketch, SketchPlacement, SketchProfiles};
    use cadmpeg_ir::design::ids::SketchId;

    let (history, lane, feature) =
        super::detached_legacy_sketch_tests::compact_profile_projection_fixture();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &lane.native_payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let pass = |sketches: &mut Vec<Sketch>| {
        let mut features = [feature.clone()];
        let mut entities = Vec::new();
        let mut losses = Vec::new();
        super::project_compact_sketch_profiles(
            &ctx,
            &mut features,
            sketches,
            &mut entities,
            std::slice::from_ref(&history),
            std::slice::from_ref(&lane),
            &mut losses,
        )
        .unwrap();
        let [feature] = features;
        (feature, entities, losses)
    };

    let mut main = Vec::new();
    let (_, entities, _) = pass(&mut main);
    assert_eq!(
        main.iter()
            .map(|sketch| sketch.id.as_str())
            .collect::<Vec<_>>(),
        ["sldprt:model:sketch#compact:1:30"]
    );
    assert_eq!(entities.len(), 4);

    let markers = SketchId::mint("sldprt:model:sketch#markers:1:30").unwrap();
    let mut sketches = vec![Sketch {
        id: markers.clone(),
        name: None,
        configuration: None,
        placement: SketchPlacement::Unresolved {},
        profiles: SketchProfiles::default(),
        native_ref: None,
    }];
    let (feature, entities, losses) = pass(&mut sketches);
    assert_eq!(
        sketches.iter().map(|sketch| &sketch.id).collect::<Vec<_>>(),
        [&markers]
    );
    assert!(entities.is_empty());
    assert!(losses.is_empty());
    assert!(matches!(
        &feature.role,
        Role::Sketch(Some(id)) if *id == markers
    ));
}

#[test]
fn a_compact_sketch_places_its_walked_texts_once() {
    use crate::carchive::reader::{TextSize, WalkedCharFormat, WalkedText};
    use crate::resolved_features::lane_cache::{CachedLaneContext, CachedLanes};

    let (history, mut lane, feature) =
        super::detached_legacy_sketch_tests::compact_profile_projection_fixture();
    lane.native_payload.extend(b"moSketchRegion_c");
    lane.native_payload.extend(0x8060u16.to_le_bytes());
    lane.native_payload.extend(4u16.to_le_bytes());
    for address in [2u16, 1, 4, 3] {
        lane.native_payload.extend(0x80e1u16.to_le_bytes());
        lane.native_payload.extend(address.to_le_bytes());
        lane.native_payload.extend([0xff; 4]);
        lane.native_payload.extend([0; 4]);
    }
    lane.classes.push(crate::records::FeatureInputClass {
        id: "line-class".into(),
        parent: lane.id.clone(),
        ordinal: 0,
        offset: 0,
        name: "sgLineHandle".into(),
    });
    let mut exact = super::ExactProfiles::default();
    exact.texts.insert(
        lane.id.clone(),
        vec![WalkedText {
            outline: std::sync::Arc::default(),
            characters: Vec::new(),
            at: 4,
            content: "Label A".to_owned(),
            position: [0.002, 0.003, 0.0],
            format: Some(WalkedCharFormat {
                outline: std::sync::Arc::default(),
                at: 0,
                font: "Font A".to_owned(),
                size: TextSize::CapHeight(0.005),
            }),
            on_path: false,
        }],
    );
    let context = CachedLaneContext {
        exact: Some(&exact),
        ..Default::default()
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &lane.native_payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut features = [feature];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    let mut texts = Vec::new();
    let mut losses = Vec::new();
    super::project_compact_sketch_profiles_with_cache(
        &ctx,
        &mut features,
        &mut sketches,
        super::CompactSketchEntities {
            projected: &mut entities,
            texts: &mut texts,
        },
        std::slice::from_ref(&history),
        CachedLanes {
            lanes: std::slice::from_ref(&lane),
            context,
        },
        &mut losses,
    )
    .unwrap();
    let [sketch] = sketches.as_slice() else {
        panic!("one compact sketch: {sketches:#?}")
    };
    assert_eq!(sketch.id.as_str(), "sldprt:model:sketch#compact:1:30");
    let [text] = texts.as_slice() else {
        panic!("one placed text: {texts:#?}")
    };
    assert_eq!(
        text.id.as_str(),
        "sldprt:model:sketch-entity#markers:1:text:4"
    );
    assert_eq!(text.sketch, sketch.id);
    assert_eq!(text.content, "Label A");
    let anchor = text.anchor.expect("an anchor");
    assert!(
        (anchor.u - 2.0).abs() < 1e-9 && (anchor.v - 3.0).abs() < 1e-9,
        "{anchor:?}"
    );

    // The marker pass that follows places no second copy and charges no
    // drop for it.
    super::project_marker_backed_sketches_with_cache(
        context,
        &ctx,
        &mut features,
        &mut sketches,
        super::MarkerSketchEntities {
            projected: &mut entities,
            held: &mut super::HeldMarkerGeometry::default(),
            texts: &mut texts,
        },
        super::MarkerSources {
            histories: std::slice::from_ref(&history),
            lanes: std::slice::from_ref(&lane),
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut losses,
    )
    .unwrap();
    let [text] = texts.as_slice() else {
        panic!("one placed text: {texts:#?}")
    };
    // The marker sketch reads no profile, so the compact sketch stays.
    assert_eq!(text.sketch.as_str(), "sldprt:model:sketch#compact:1:30");
    assert!(
        sketches.iter().any(|sketch| sketch.id == text.sketch),
        "{texts:#?}"
    );
    assert!(
        losses
            .iter()
            .all(|loss| loss.code != crate::loss::SldprtLossCode::SketchTextDropped.kind()),
        "{losses:#?}"
    );
}
