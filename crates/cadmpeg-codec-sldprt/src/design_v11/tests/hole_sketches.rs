// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::dressup::{Bore, Hole, HolePositions, HoleShape};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_test_support::ids::mint;

use super::hole_start::{hole_case_setup, hole_name_record, project_hole_positioned};
use super::timeline_feature;
use crate::test_support::hops::EdgeLane;

/// The bore of `hole`.
fn bore(hole: &Hole) -> &Bore {
    let HoleShape::Bore(bore) = &hole.shape else {
        panic!("expected bore")
    };
    bore
}

/// The first pick of the positions of `Hole1`, and whether its bore states a
/// diameter, in a part whose history is `keywords`, whose features are
/// `features` in history order, and whose position reference names the sketch
/// `named`.
fn positioned_hole(keywords: &str, features: &[&str], named: &str) -> (Option<PickTarget>, bool) {
    let classes: Vec<(&str, &str, u32)> = (10..)
        .zip(features)
        .map(|(id, &name)| {
            let class = if name == "Hole1" {
                "moHoleWzd_c"
            } else {
                "moProfileFeature_c"
            };
            (class, name, id)
        })
        .collect();
    let (ir, native) = hole_case_setup(keywords, &classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = classes
        .iter()
        .enumerate()
        .map(|(ordinal, &(_, name, id))| {
            let ordinal = u32::try_from(ordinal).unwrap();
            hole_name_record(&lane.id, ordinal, 100 * u64::from(ordinal + 1), name, id)
        })
        .collect();
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, _) =
        project_hole_positioned(&ir, &native.feature_histories, lane, &[], witnessed, named);
    let FeatureOperation::Hole(hole) = &timeline_feature(&timeline, "Hole1").definition.operation
    else {
        panic!("hole");
    };
    let HolePositions::Points { points, .. } = &hole.positions else {
        panic!("expected points")
    };
    let position = match &points.picks {
        Picks::Named(picks) => Some(picks.as_slice()[0].target.clone()),
        _ => None,
    };
    (position, bore(hole).diameter.is_some())
}

/// The sketch before the hole holds the positions where the hole's one child
/// carries its diameter, and the sketch after that child does not; of two
/// children, the one that carries no diameter holds them (`sldprt.md` §2).
#[test]
fn a_position_reference_to_the_profile_of_the_hole_names_its_profile() {
    let sketch1 = PickTarget::Sketch(mint::<SketchId>("sldprt:model:sketch#test:Sketch1"));
    let keywords = r#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="12"/>
        <Sketch Name="Sketch2" Type="ProfileFeature" id="12">
            <Dimension Name="Hole Dia.">&lt;MOD-DIAM&gt;9mm</Dimension>
            <Dimension Name="Hole Depth">19.75mm</Dimension>
            <Dimension Name="Drill Angle">118°</Dimension>
        </Sketch>
    </Keywords>"#;
    assert_eq!(
        positioned_hole(keywords, &["Sketch1", "Hole1", "Sketch2"], "Sketch2"),
        (Some(sketch1.clone()), true)
    );
    let keywords = r#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="12"/>
        <Sketch Name="Sketch2" Type="ProfileFeature" id="12">
            <Dimension Name="Hole Dia.">&lt;MOD-DIAM&gt;9mm</Dimension>
            <Dimension Name="Hole Depth">19.75mm</Dimension>
            <Dimension Name="Drill Angle">118°</Dimension>
        </Sketch>
        <Sketch Name="Sketch3" Type="ProfileFeature" id="13"/>
    </Keywords>"#;
    assert_eq!(
        positioned_hole(
            keywords,
            &["Sketch1", "Hole1", "Sketch2", "Sketch3"],
            "Sketch2"
        ),
        (Some(sketch1.clone()), true)
    );
    let keywords = r#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10">
            <Dimension Name="D1">25mm</Dimension>
            <Dimension Name="D2">25mm</Dimension>
        </Sketch>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10,12"/>
        <Sketch Name="Sketch2" Type="ProfileFeature" id="12">
            <Dimension Name="Thru Hole Dia.">&lt;MOD-DIAM&gt;8.4mm</Dimension>
            <Dimension Name="Thru Hole Depth">35mm</Dimension>
        </Sketch>
    </Keywords>"#;
    assert_eq!(
        positioned_hole(keywords, &["Sketch1", "Hole1", "Sketch2"], "Sketch2"),
        (Some(sketch1), true)
    );
}
