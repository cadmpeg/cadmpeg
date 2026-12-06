// SPDX-License-Identifier: Apache-2.0
//! Native dimension and cosmetic thread readings.

use crate::history::parameters::format_native_scalar;
use crate::history::tests::{feature, feature_input_lane};
use crate::records::{FeatureContent, FeatureHistory};
use std::collections::BTreeMap;

#[test]
fn native_scalar_refresh_preserves_radial_dimension_semantics() {
    let profile = feature("profile", Some("212"), 1);

    assert_eq!(
        format_native_scalar(&profile, "bore", 0.0042, Some("<MOD-DIAM>4.2")).as_deref(),
        Some("<MOD-DIAM>4.2")
    );
    assert_eq!(
        format_native_scalar(&profile, "radius", 0.003, Some("&lt;MOD-RHO&gt;3")).as_deref(),
        Some("&lt;MOD-RHO&gt;3")
    );
}

/// A native scalar in metres whose millimetre value overflows has no
/// expression; it was written as `inf`.
#[test]
fn native_scalar_whose_millimetre_value_overflows_has_no_expression() {
    let profile = feature("profile", Some("212"), 1);

    assert_eq!(
        format_native_scalar(&profile, "bore", 1.0e306, Some("<MOD-DIAM>4.2")),
        None
    );
}
#[test]
fn cosmetic_thread_inherits_one_threaded_hole_major_diameter() {
    let mut hole = feature("hole", Some("10"), 0);
    hole.input_class = Some("moHoleWzd_c".into());
    hole.properties.insert(
        cadmpeg_core::nonblank_literal!("DissectableChildren"),
        "11".into(),
    );

    let mut profile = feature("profile", Some("11"), 1);
    profile.kind = "Sketch".into();
    profile.input_class = Some("moProfileFeature_c".into());
    profile.parameters = [
        (
            cadmpeg_core::nonblank_literal!("bore"),
            "<MOD-DIAM>2.5".into(),
        ),
        (cadmpeg_core::nonblank_literal!("drill depth"), "7.5".into()),
        (
            cadmpeg_core::nonblank_literal!("major"),
            "<MOD-DIAM>3".into(),
        ),
        (cadmpeg_core::nonblank_literal!("thread depth"), "6".into()),
        (cadmpeg_core::nonblank_literal!("angle"), "118°".into()),
    ]
    .into();
    profile.content = ["bore", "drill depth", "major", "thread depth", "angle"]
        .into_iter()
        .map(|name| FeatureContent::Dimension(name.into()))
        .collect();

    let mut thread = feature("thread", Some("12"), 2);
    thread.input_class = Some("moCosmeticThread_c".into());
    let thread_id = thread.id.clone();
    let hole_id = hole.id.clone();
    let mut history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![hole, profile, thread],
    };
    let mut lane = feature_input_lane("lane", None);
    lane.surface_selections
        .push(crate::records::FeatureInputSurfaceSelection {
            id: "selection".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: 0,
            selector: 0,
            kind: crate::records::FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "thread-name".into(),
            feature_ref: thread_id,
            producer_feature_refs: vec![hole_id.clone()],
            terminal_feature_ref: Some(hole_id),
            components: Vec::new(),
        });

    crate::resolved_features::holes::enrich_history_cosmetic_thread_diameters(
        std::slice::from_mut(&mut history),
        &[lane],
    );
    assert_eq!(
        history.features[2].parameters.get("D2"),
        Some(&"<MOD-DIAM>3mm".to_string())
    );
}
