//! The walls of ribs.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::swept::{Rib, RibGrowth};
use cadmpeg_ir::design::options::Thickness;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::surface_words::{SurfaceWords, WalkedSurfaces};
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

/// The rib whose object holds the flags `flags`, and whether the decoder notes that it assumes
/// what they mean.
fn rib(flags: Option<u32>) -> (Rib, bool) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Feature Name="Rib1" id="9"><Dimension Name="D1">2mm</Dimension><Dimension Name="D3">2deg</Dimension></Feature></Keywords>"#,
        &[("moExtrusion_c", "Boss", 5), ("moRib_c", "Rib1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    // The object ends the lane.
    let end = lane.native_payload.len();
    let words = flags.map(|flags| (end, SurfaceWords::Rib { flags }));
    let surfaces = WalkedSurfaces {
        words: words.into_iter().collect(),
        ..WalkedSurfaces::default()
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).surfaces = surfaces;
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let Operation::Rib(rib) = &timeline_feature(&timeline, "Rib1").definition.operation else {
        panic!("expected a rib")
    };
    let mut notes = typed.operations.iter();
    let assumed = SldprtLossCode::DesignRibWordsAssumed.kind();
    ((**rib).clone(), notes.any(|note| note.code == assumed))
}

#[test]
fn a_rib_grows_and_stands_as_its_flags_state() {
    let (across, assumed) = rib(Some(0x162));
    assert!(assumed);
    assert_eq!(across.growth, Some(RibGrowth::InPlane));
    assert_eq!(across.flipped, Some(Dimension::Literal(false)));
    assert!(matches!(across.thickness, Some(Thickness::Symmetric(_))));
    assert!(across.draft.is_some());
    let (along, _) = rib(Some(0x71));
    assert_eq!(along.growth, Some(RibGrowth::Normal));
    assert_eq!(along.flipped, Some(Dimension::Literal(true)));
    assert!(matches!(
        along.thickness,
        Some(Thickness::OneSide { side: None, .. })
    ));
}

#[test]
fn a_rib_without_flags_states_no_growth() {
    let (rib, assumed) = rib(None);
    assert!(!assumed);
    assert_eq!((rib.growth, rib.flipped), (None, None));
}
