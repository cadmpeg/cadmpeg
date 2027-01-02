// SPDX-License-Identifier: Apache-2.0
//! The operands of the mold features.

use super::super::objects;
use super::*;
use crate::carchive::molds::WalkedMold;
use crate::carchive::reader::WalkedEntity;
use crate::design_v11::tests::typed_timeline_with;
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::ops::surface::PatchBounds;
use cadmpeg_ir::design::options::NativeOption;

/// The operation of a feature of `class`, whose object names what `mold` holds, and what its notes
/// state. The datums 5 and 6 stand for the operands.
fn operation(class: &str, mold: Option<WalkedMold>) -> (Operation, String) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane1" id="5"/><Feature Name="Plane2" id="6"/><Feature Name="Last" id="9"/></Keywords>"#,
        &[
            ("moRefPlane_c", "Plane1", 5),
            ("moRefPlane_c", "Plane2", 6),
            (class, "Last", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Last");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).molds = vec![(at, mold)];
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let code = SldprtLossCode::DesignMoldOperandNative.kind();
    let states = typed.operations.iter().any(|note| note.code == code);
    let operation = timeline_feature(&timeline, "Last")
        .definition
        .operation
        .clone();
    let shut_off = class == "moMoldShutOffSrf_c";
    assert!(states || shut_off);
    let notes = typed.operations.iter().map(|note| note.message.as_str());
    (operation, notes.collect())
}

fn datum(source: u32) -> WalkedEntity {
    WalkedEntity::Datum(source)
}

const EDGES: &str = "the edges of a mold feature";
const DIRECTION: &str = "the direction of a mold feature";

#[test]
fn a_parting_line_keeps_its_operands_as_options() {
    let line = |source| WalkedMold::PartingLine {
        edges: vec![Some(datum(source))],
        direction: Some(datum(source)),
        draft: 0.05,
    };
    for (mold, known) in [
        (Some(line(5)), true),
        (Some(line(999)), false),
        (None, false),
    ] {
        let (operation, notes) = operation("moMoldPartingLine_c", mold);
        let Operation::Curve(curve) = operation else {
            panic!("a curve")
        };
        assert_eq!(!notes.contains(EDGES), known);
        assert_eq!(!notes.contains(DIRECTION), known);
        let names = curve.native_options.keys().map(ToString::to_string);
        let names = names.collect::<Vec<_>>();
        assert_eq!(names.contains(&"sldprt:direction".to_owned()), known);
    }
}

#[test]
fn a_parting_surface_follows_its_edges() {
    let surface = WalkedMold::PartingSurface {
        edges: vec![Some(datum(5))],
        direction: Some(datum(5)),
    };
    let (operation, notes) = operation("moMoldPartingGeom_c", Some(surface));
    let Operation::ImplicitSweep(sweep) = operation else {
        panic!("a sweep")
    };
    assert!(!notes.contains(EDGES) && !notes.contains(DIRECTION));
    assert!(matches!(
        sweep.spine.map(|spine| spine.picks),
        Some(Picks::Named(_))
    ));
}

#[test]
fn a_shut_off_surface_states_one_loop_by_its_segments_and_several_as_a_profile() {
    let first = (vec![Some(datum(5)), Some(datum(5))], 2);
    let second = (vec![Some(datum(6))], 2);
    let one = vec![first.clone()];
    for (loops, segments) in [(one, Some(2)), (vec![first, second], None)] {
        let shut_off = WalkedMold::ShutOff(loops);
        let (operation, notes) = operation("moMoldShutOffSrf_c", Some(shut_off));
        let Operation::Patch(patch) = operation else {
            panic!("a patch")
        };
        assert!(!notes.contains("the boundary of a patch"));
        match (&patch.bounds, segments) {
            (PatchBounds::Loops { outer, inner }, Some(segments)) => {
                assert_eq!((outer.len(), inner.len()), (segments, 0));
            }
            (PatchBounds::Profile(profile), None) => {
                assert!(
                    matches!(&profile.picks, Picks::Named(edges) if edges.as_slice().len() == 2)
                );
            }
            (bounds, _) => panic!("{bounds:?}"),
        }
    }
}

#[test]
fn a_tooling_split_takes_the_surfaces_that_its_object_lists() {
    for (source, known) in [(5, true), (999, false)] {
        let lists = [1, 2, 3].map(|_| vec![Some(datum(source))]);
        let split = Some(WalkedMold::Split(lists));
        let (operation, notes) = operation("moMoldCoreCavitySolids_c", split);
        let Operation::BoundaryFill(fill) = operation else {
            panic!("a boundary fill")
        };
        // The surfaces bound the kept cells and name no point in them.
        assert!(matches!(
            &fill.cells[..],
            [cell] if !matches!(cell.picks, Picks::Named(_))
        ));
        assert!(notes.contains("the cells a tooling split keeps"));
        for name in ["core", "cavity"] {
            let bodies = fill
                .native_options
                .iter()
                .find_map(|(option, value)| option.as_str().ends_with(name).then_some(value));
            let Some(NativeOption::Selection(bodies)) = bodies else {
                panic!("the {name} surfaces")
            };
            assert_eq!(matches!(bodies.picks, Picks::Named(_)), known);
        }
        assert_eq!(matches!(fill.tools.picks, Picks::Named(_)), known);
        assert!(notes.contains("the block sketch of a tooling split"));
    }
}
