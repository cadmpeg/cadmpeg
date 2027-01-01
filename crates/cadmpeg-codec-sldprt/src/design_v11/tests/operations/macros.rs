// SPDX-License-Identifier: Apache-2.0
//! The references and the settings of macro features.

use super::*;
use crate::carchive::reader::{MacroReference, WalkedEntity, WalkedMacro};
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

#[test]
fn a_mounting_boss_keeps_its_references_and_settings_as_options() {
    for (references, known) in [(&[5, 5][..], true), (&[5, 999], false), (&[], false)] {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Feature Name="Plane1" id="5"/><Feature Name="Boss" id="9"><Dimension Name="BossDraft">1deg</Dimension><Dimension Name="BossDiam">5mm</Dimension></Feature></Keywords>"#,
            &[("moRefPlane_c", "Plane1", 5), ("moMacroFeature_c", "Boss", 9)],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let references = references.iter();
        let part = WalkedMacro {
            references: references
                .map(|source| Some(MacroReference::Entity(WalkedEntity::Datum(*source))))
                .collect(),
            marks: vec![16, 1],
            settings: vec![("BossType".to_owned(), 2, "1".to_owned())],
        };
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &native.feature_input_lanes[0].id).macros = vec![(9, part)];
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let Operation::ImplicitSweep(sweep) =
            &timeline_feature(&timeline, "Boss").definition.operation
        else {
            panic!("a sweep")
        };
        let names = sweep.native_options.keys().map(ToString::to_string);
        let names = names.collect::<Vec<_>>();
        assert_eq!(names.contains(&"sldprt:references".to_owned()), known);
        for name in ["BossDiam", "BossDraft", "reference_marks", "settings"] {
            assert!(names.contains(&format!("sldprt:{name}")), "{name}");
        }
        let mut notes = typed.operations.iter();
        let code = SldprtLossCode::DesignMacroOperandNative.kind();
        assert!(notes.clone().any(|note| note.code == code));
        let unread = "the references of a macro feature";
        assert_eq!(notes.any(|note| note.message.contains(unread)), !known);
    }
}

/// A reference to a point or a curve of a sketch keeps the sketch and the slot.
#[test]
fn a_reference_in_a_sketch_keeps_its_slot() {
    use cadmpeg_ir::design::options::NativeOption;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Sketch Name="Sketch1" id="5"/><Feature Name="Boss" id="9"><Dimension Name="BossDraft">1deg</Dimension></Feature></Keywords>"#,
        &[("mo3DProfileFeature_c", "Sketch1", 5), ("moMacroFeature_c", "Boss", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let reference = MacroReference::InSketch {
        sketch: 5,
        slot: 26,
    };
    let part = WalkedMacro {
        references: vec![Some(reference)],
        ..WalkedMacro::default()
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &native.feature_input_lanes[0].id).macros = vec![(9, part)];
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let Operation::ImplicitSweep(sweep) = &timeline_feature(&timeline, "Boss").definition.operation
    else {
        panic!("a sweep")
    };
    let mut options = sweep.native_options.iter();
    let references = options.find(|(name, _)| name.as_str() == "sldprt:references");
    let Some((_, NativeOption::List(references))) = references else {
        panic!("references")
    };
    let [NativeOption::List(reference)] = &references[..] else {
        panic!("one reference with a slot")
    };
    assert!(matches!(
        reference[..],
        [
            NativeOption::Selection(_),
            NativeOption::Integer(Dimension::Literal(26))
        ]
    ));
}
