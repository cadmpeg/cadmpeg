//! The form, the tools and the faces of split lines.

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::body::{Split, SplitMethod, SplitMode, SplitTool};
use cadmpeg_ir::design::selection::Picks;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::{WalkedEntity, WalkedSplitForm, WalkedSplitLine};
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;

/// The split that the split line of `form` with `tools` states, and whether its direction is noted
/// as assumed.
fn split(form: WalkedSplitForm, tools: Vec<Option<WalkedEntity>>) -> (Split, bool) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane1" id="5"/><Feature Name="Boss1" id="7"/><Feature Name="Split1" id="9"/></Keywords>"#,
        &[
            ("moRefPlane_c", "Plane1", 5),
            ("moExtrusion_c", "Boss1", 7),
            ("moPLine_c", "Split1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let line = WalkedSplitLine {
        feature: 9,
        form,
        tools,
        faces: vec![Some(WalkedEntity::Face(vec![74, 7, 1, 0, 1]))],
    };
    let mut exact = ExactProfiles::default();
    exact.insert_split_lines(&lane.id, vec![line]);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Split1");
    let Operation::Split(split) = &feature.definition.operation else {
        panic!("expected a split")
    };
    let code = SldprtLossCode::DesignSplitLineDirectionAssumed.kind();
    let assumed = typed.operations.iter().any(|note| note.code == code);
    ((**split).clone(), assumed)
}

#[test]
fn a_split_line_by_intersection_takes_its_plane_and_its_faces() {
    let plane = Some(WalkedEntity::Datum(5));
    let (split, assumed) = split(WalkedSplitForm::Intersection, vec![plane]);
    assert!(!assumed);
    let SplitMode::ByTools {
        targets: Some(targets),
        tools,
        method,
        ..
    } = &split.mode
    else {
        panic!("a split by tools")
    };
    assert!(matches!(targets.picks, Picks::Named(_)));
    assert!(matches!(tools, SplitTool::Plane(_)));
    assert_eq!(*method, Some(SplitMethod::Intersect));
}

#[test]
fn a_projected_split_line_keeps_the_byte_of_one_direction() {
    let option = cadmpeg_ir::codec_name!("sldprt:one_way_projection");
    for one_way in [None, Some(false), Some(true)] {
        let (split, assumed) = split(WalkedSplitForm::Projection { one_way }, Vec::new());
        assert_eq!(assumed, one_way.is_some());
        let stated = split.native_options.contains_key(&option);
        assert_eq!(stated, one_way == Some(true));
        // No sketch is known, so no projection is stated.
        assert!(matches!(
            split.mode,
            SplitMode::ByTools { method: None, .. }
        ));
    }
}
