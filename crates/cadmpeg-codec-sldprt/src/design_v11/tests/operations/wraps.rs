//! The effect, the depth and the face of wraps.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::dressup::{Emboss, EmbossEffect};
use cadmpeg_ir::design::selection::Picks;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::{WalkedEntity, WalkedWrap};
use crate::resolved_features::profiles::ExactProfiles;

/// The wrap whose object holds the byte `kind` and a depth of 0.1 mm.
/// The wrap whose kind byte is `kind` and whose record shows `shown` as `D1`, with whether its kind
/// is charged as assumed.
fn wrap_of(kind: u8, shown: &str) -> (Emboss, bool) {
    let history = [
        r#"<Keywords Name="Part"><Feature Name="Boss1" id="7"/><Feature Name="Wrap1" id="9"><Dimension Name="D1">"#,
        shown,
        "</Dimension></Feature></Keywords>",
    ];
    let ir = part_with_history(
        history.concat().as_bytes(),
        &[("moExtrusion_c", "Boss1", 7), ("moEmboss_c", "Wrap1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let wrap = WalkedWrap {
        feature: 9,
        depth_m: 0.0001,
        kind,
        face: Some(WalkedEntity::Face(vec![74, 7, 1, 0, 1])),
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).wraps = vec![wrap];
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Wrap1");
    let Operation::Emboss(emboss) = &feature.definition.operation else {
        panic!("expected a wrap")
    };
    let code = crate::loss::SldprtLossCode::DesignWrapKindAssumed;
    let assumed = super::super::noted(&typed.operations, code).is_some();
    ((**emboss).clone(), assumed)
}

fn wrapped(kind: u8, shown: &str) -> Emboss {
    let (wrap, assumed) = wrap_of(kind, shown);
    assert!(!assumed);
    wrap
}

/// The kind that the bytes `1` and `2` do not state is the one that raises the sketch.
#[test]
fn a_wrap_of_the_kind_zero_raises_its_sketch_as_an_assumption() {
    let (wrap, assumed) = wrap_of(0, "0.1mm");
    assert!(matches!(
        wrap.effect,
        EmbossEffect::Emboss { depth: Some(_) }
    ));
    assert!(assumed);
}

#[test]
fn the_kind_of_a_wrap_sinks_or_imprints_its_sketch() {
    let sunk = wrapped(1, "0.1mm");
    assert!(matches!(
        sunk.effect,
        EmbossEffect::Engrave {
            depth: Some(Dimension::Parameter(_))
        }
    ));
    // The bodies that the wrap changes are unread.
    assert!(sunk.targets.is_some());
    let face = sunk.face.expect("the face");
    assert!(matches!(face.picks, Picks::Named(_)));
    assert_eq!(wrapped(2, "0.1mm").effect, EmbossEffect::Scribe);
    assert!(matches!(
        wrapped(5, "0.1mm").effect,
        EmbossEffect::Native(_)
    ));
}

/// A wrap whose record lists a dimension of its sketch keeps its own depth.
#[test]
fn a_wrap_takes_its_depth_from_its_object() {
    let EmbossEffect::Engrave {
        depth: Some(Dimension::Literal(depth)),
    } = wrapped(1, "14mm").effect
    else {
        panic!("a stored depth")
    };
    assert!((depth.get() - 0.1).abs() < 1e-9);
}
