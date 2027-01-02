// SPDX-License-Identifier: Apache-2.0
//! The operand groups of a Sweep, a Loft and the flanges in another component.

use super::split_sketch_tool::{in_spatial_sketch, with_sketch_lines};
use super::*;
use crate::design_v11::extrude::tests::profile_place::{component, path, place, raised};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignLoftConstruction, DesignSweepConstruction,
};
use cadmpeg_f3d_native::records::feature::scope::DesignSweepScope;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::ops::swept::SectionForm;
use cadmpeg_ir::design::selection::PickContext;

const HOLDER: &str = "the component that holds a selection of the feature";

fn of_root_operand(held: DesignParameterScope, z: f64) -> Document {
    let mut document = Document::new([held])
        .groups([
            group(0, 100, &[101], DesignOperandRole::PROFILE),
            group(1, 110, &[111], DesignOperandRole::PROFILE),
        ])
        .occurrences(&["1"]);
    document.occurrences[0].prototype = component("n");
    document.occurrences[0].transform = raised(z);
    document.component = Some(component("n"));
    document.records.design_parameter_scopes[0].operand_places = vec![DesignProfilePlaces {
        group_record_index: 100,
        own: place(&["1"], 1.0),
        source: place(&[], 0.0),
    }];
    document
}

fn sweep() -> DesignScopePayload {
    DesignScopePayload::Sweep(Some(DesignSweepScope {
        construction: Some(DesignSweepConstruction {
            operation: DesignExtrudeOperation::Join,
            operation_offset: 0,
            values: crate::test_support::reals([1.0, 0.0]).to_vec(),
            record_indexes: vec![30, 31],
            value_offsets: Vec::new(),
            orientation: None,
            profile_scaling: None,
            guide_faces: None,
            chain_selection: None,
            solid_flag: None,
        }),
        sweep_profile: None,
    }))
}

fn loft() -> DesignScopePayload {
    DesignScopePayload::Loft(Some(DesignLoftConstruction {
        operation: DesignExtrudeOperation::NewBody,
        operation_offset: 29,
        reference_target: None,
        section_records: vec![99, 109],
        rail_groups: Vec::new(),
        closed_flag: None,
        solid_flag: None,
        merge_flag: None,
        first_condition: None,
        last_condition: None,
    }))
}

const HELD: [fn() -> DesignParameterScope; 4] = [
    || scope(sweep()),
    || scope(loft()),
    || scope(DesignFeatureKind::BaseFlange),
    || scope(DesignFeatureKind::ContourFlange),
];

#[test]
fn an_operand_whose_component_moved_since_the_pick_is_charged() {
    for held in HELD {
        for (z, charged) in [(10.0, false), (30.0, true)] {
            let stated = of_root_operand(held(), z).stated();
            assert_eq!(stated.lost(HOLDER), charged, "{z}: {:?}", stated.losses);
        }
    }
}

#[test]
fn an_operand_of_an_archive_member_in_another_frame_is_charged_where_it_did_not_move() {
    for held in HELD {
        for (own, charged) in [(1.0, true), (0.0, false)] {
            let mut document = of_root_operand(held(), 10.0).in_archive();
            document.records.design_parameter_scopes[0].operand_places[0].own = place(&["1"], own);
            let stated = document.stated();
            assert_eq!(stated.lost(HOLDER), charged, "{own}: {:?}", stated.losses);
        }
    }
}

#[test]
fn a_member_that_states_its_component_keeps_the_charge_of_its_operands() {
    for held in HELD {
        for (own, charged) in [(1.0, true), (0.0, false)] {
            let mut document = of_root_operand(held(), 10.0)
                .in_archive()
                .stating_component();
            document.records.design_parameter_scopes[0].operand_places[0].own = place(&["1"], own);
            let stated = document.stated();
            assert_eq!(stated.lost(HOLDER), charged, "{own}: {:?}", stated.losses);
        }
    }
}

/// A feature with the role of its second group of Sketch lines.
type OfLines = (fn() -> DesignParameterScope, Option<DesignOperandRole>);

const OF_LINES: [OfLines; 4] = [
    (|| scope(sweep()), Some(DesignOperandRole::ROLE_0X5)),
    (|| scope(loft()), Some(DesignOperandRole::PROFILE)),
    (|| scope(DesignFeatureKind::BaseFlange), None),
    (|| scope(DesignFeatureKind::ContourFlange), None),
];

/// The feature `held` in a component, with one line of a root Sketch in each
/// group. The component was raised by `picked` centimetres at the pick and is by
/// `z` millimetres now.
fn of_root_lines((held, second): OfLines, picked: f64, z: f64) -> Document {
    let second = second.map(|role| group(1, 110, &[102], role));
    let groups = std::iter::once(group(0, 100, &[101], DesignOperandRole::PROFILE)).chain(second);
    let document = Document::new([held()]).groups(groups).occurrences(&["1"]);
    let mut document = with_sketch_lines(document);
    document.occurrences[0].prototype = component("n");
    document.occurrences[0].transform = raised(z);
    document.component = Some(component("n"));
    document.records.design_parameter_scopes[0].operand_places = [100, 110]
        .into_iter()
        .take(1 + usize::from(second_group(&document)))
        .map(|group_record_index| DesignProfilePlaces {
            group_record_index,
            own: place(&["1"], picked),
            source: place(&[], 0.0),
        })
        .collect();
    document
}

fn second_group(document: &Document) -> bool {
    document.records.design_construction_operand_groups.len() == 2
}

fn line_sketch() -> SketchId {
    SketchId::mint("synthetic:test:sketch#tool").unwrap()
}

/// The contexts of the picks, by operand group. Each group picks one Sketch entity.
fn contexts(stated: &Stated) -> Vec<Option<&PickContext>> {
    let operands = match &stated.operation {
        FeatureOperation::Sweep(sweep) => {
            let SweepSection::Profile(profile) = &sweep.section else {
                panic!("expected a profile")
            };
            vec![picks(profile), picks(&sweep.path)]
        }
        FeatureOperation::Loft(loft) => loft
            .sections
            .iter()
            .map(|section| {
                let SectionForm::Profile(profile) = &section.form else {
                    panic!("expected a profile")
                };
                picks(profile)
            })
            .collect(),
        FeatureOperation::SheetMetal(sheet) => match &sheet.kind {
            SheetMetalKind::Wall { profile, .. } => vec![picks(profile)],
            _ => {
                let name = cadmpeg_ir::codec_name!("f3d:contour_flange_profile");
                let Some(NativeOption::Selection(profile)) = sheet.native_options.get(&name) else {
                    panic!("expected a profile")
                };
                vec![picks(profile)]
            }
        },
        other => panic!("another operation: {other:?}"),
    };
    operands
        .into_iter()
        .map(|picks| {
            let [pick] = picks else {
                panic!("expected one pick")
            };
            assert!(
                matches!(
                    pick.target,
                    PickTarget::SketchEntity(_) | PickTarget::SpatialSketchEntity(_)
                ),
                "{pick:?}"
            );
            pick.context.as_ref()
        })
        .collect()
}

fn from_part(target: Option<&str>) -> PickContext {
    PickContext::InContext {
        assembly: cadmpeg_ir::design::selection::DefinitionRef::new(crate::tree::file_root_id()),
        own: Some(path(&["1"])),
        target: target.map(|key| path(&[key])),
    }
}

/// cadir-v11.md §5.8: a pick without a context lies in the component of the
/// feature.
#[test]
fn sketch_lines_of_another_component_name_it_where_it_stands_as_at_the_pick() {
    for held in OF_LINES {
        for (picked, z, has_context, charged) in [
            (1.0, 10.0, true, false),
            (0.0, 0.0, false, false),
            (1.0, 30.0, false, true),
            (0.0, 30.0, false, true),
        ] {
            let stated = of_root_lines(held, picked, z).stated();
            let context = has_context.then(|| from_part(None));
            let held = contexts(&stated);
            assert!(
                held.iter().all(|held| *held == context.as_ref()),
                "{picked} {z}: {held:?}"
            );
            assert_eq!(
                stated.lost(HOLDER),
                charged,
                "{picked} {z}: {:?}",
                stated.losses
            );
        }
    }
}

#[test]
fn entities_of_a_spatial_sketch_name_its_component_where_it_stands_as_at_the_pick() {
    for held in OF_LINES {
        for (owner, picked, z, has_context, charged) in [
            (None, 1.0, 10.0, true, false),
            (None, 0.0, 0.0, false, false),
            (None, 1.0, 30.0, false, true),
            (Some("other"), 1.0, 10.0, false, true),
        ] {
            let mut document = in_spatial_sketch(of_root_lines(held, picked, z));
            document.spatial_sketch_component = owner.map(component);
            let stated = document.stated();
            let context = has_context.then(|| from_part(None));
            let held = contexts(&stated);
            assert!(
                held.iter().all(|held| *held == context.as_ref()),
                "{picked} {z}: {held:?}"
            );
            assert_eq!(
                stated.lost(HOLDER),
                charged,
                "{picked} {z}: {:?}",
                stated.losses
            );
        }
    }
}

#[test]
fn a_feature_of_the_root_component_names_the_component_of_its_spatial_sketch() {
    for held in OF_LINES {
        let mut document = in_spatial_sketch(of_root_lines(held, 1.0, 10.0));
        document.component = None;
        document.spatial_sketch_component = Some(component("n"));
        for places in &mut document.records.design_parameter_scopes[0].operand_places {
            std::mem::swap(&mut places.own, &mut places.source);
        }
        let stated = document.stated();
        let context = PickContext::Occurrence(path(&["1"]));
        let held = contexts(&stated);
        assert!(held.iter().all(|held| *held == Some(&context)), "{held:?}");
        assert!(!stated.lost(HOLDER), "{:?}", stated.losses);
    }
}

#[test]
fn a_feature_of_the_root_component_names_the_component_of_its_sketch_lines() {
    for held in OF_LINES {
        let mut document = of_root_lines(held, 1.0, 10.0);
        document.component = None;
        document
            .sketch_components
            .insert(line_sketch(), component("n"));
        for places in &mut document.records.design_parameter_scopes[0].operand_places {
            std::mem::swap(&mut places.own, &mut places.source);
        }
        let stated = document.stated();
        let context = PickContext::Occurrence(path(&["1"]));
        let held = contexts(&stated);
        assert!(held.iter().all(|held| *held == Some(&context)), "{held:?}");
        assert!(!stated.lost(HOLDER), "{:?}", stated.losses);
    }
}

/// The second locator names the root component, and the Sketch belongs to
/// another component.
#[test]
fn sketch_lines_with_another_owner_than_their_locator_are_charged() {
    for held in OF_LINES {
        for (picked, z, charged) in [(1.0, 10.0, true), (0.0, 0.0, false)] {
            let mut document = of_root_lines(held, picked, z);
            document
                .sketch_components
                .insert(line_sketch(), component("other"));
            let stated = document.stated();
            assert!(contexts(&stated).iter().all(Option::is_none), "{picked}");
            assert_eq!(
                stated.lost(HOLDER),
                charged,
                "{picked}: {:?}",
                stated.losses
            );
        }
    }
}

#[test]
fn two_groups_of_one_feature_name_two_components() {
    for held in &OF_LINES[..2] {
        for (z, moved) in [(5.0, false), (7.0, true)] {
            let mut document = of_root_lines(*held, 1.0, 10.0);
            let mut other = document.occurrences[0].clone();
            other.id = occurrence("2");
            other.prototype = component("m");
            other.transform = raised(z);
            document.definitions[0].occurrences.push(other.id.clone());
            document.occurrences.push(other);
            let sketch = SketchId::mint("synthetic:test:sketch#other").unwrap();
            document.sketches.entities[0].sketch = sketch.clone();
            document.sketch_components.insert(sketch, component("m"));
            document.records.design_parameter_scopes[0].operand_places[0].source =
                place(&["2"], 0.5);
            let stated = document.stated();
            let first = (!moved).then(|| from_part(Some("2")));
            assert_eq!(
                contexts(&stated),
                [first.as_ref(), Some(&from_part(None))],
                "{z}"
            );
            assert_eq!(stated.lost(HOLDER), moved, "{z}: {:?}", stated.losses);
        }
    }
}

#[test]
fn sketch_lines_of_an_archive_member_state_no_context() {
    for held in OF_LINES {
        for stating in [false, true] {
            for (picked, charged) in [(1.0, true), (0.0, false)] {
                let mut document = of_root_lines(held, picked, 10.0).in_archive();
                if stating {
                    document = document.stating_component();
                }
                document
                    .sketch_components
                    .insert(line_sketch(), crate::tree::file_root_id());
                for curve in &mut document.records.sketch_curve_identities {
                    curve.id = curve.id.replacen("f3d:", &format!("f3d:{MEMBER}"), 1);
                }
                let curves = document.records.sketch_curve_identities.iter();
                for (entity, curve) in document.sketches.entities.iter_mut().zip(curves) {
                    entity.native_ref = cadmpeg_ir::native::native_record_id(&curve.id);
                }
                let stated = document.stated();
                assert!(contexts(&stated).iter().all(Option::is_none), "{picked}");
                assert_eq!(
                    stated.lost(HOLDER),
                    charged,
                    "{picked} {stating}: {:?}",
                    stated.losses
                );
            }
        }
    }
}

#[test]
fn a_path_of_a_sketch_line_and_another_entity_is_charged_outside_the_frame_of_the_feature() {
    for (picked, z, charged) in [(0.0, 0.0, false), (1.0, 10.0, true), (1.0, 30.0, true)] {
        let mut document = of_root_lines(OF_LINES[0], picked, z);
        document.records.design_construction_operand_groups[1] =
            group(1, 110, &[102, 199], DesignOperandRole::ROLE_0X5);
        document.records.design_parameter_scopes[0]
            .operand_places
            .remove(0);
        let stated = document.stated();
        let FeatureOperation::Sweep(sweep) = &stated.operation else {
            panic!("expected a sweep")
        };
        let [line, other] = picks(&sweep.path) else {
            panic!("expected two picks: {:?}", sweep.path)
        };
        assert!(matches!(line.target, PickTarget::SketchEntity(_)));
        assert!(matches!(other.target, PickTarget::Native { within: None }));
        assert_eq!((&line.context, &other.context), (&None, &None));
        assert_eq!(
            stated.lost(HOLDER),
            charged,
            "{picked} {z}: {:?}",
            stated.losses
        );
    }
}

/// The places of the locators stand, and the Sketch belongs to a component that
/// stands apart from them.
#[test]
fn a_path_of_a_sketch_line_and_another_entity_is_charged_where_the_sketch_stands_apart() {
    for (z, charged) in [(0.0, false), (5.0, true)] {
        let mut document = of_root_lines(OF_LINES[0], 0.0, 0.0);
        let mut other = document.occurrences[0].clone();
        other.id = occurrence("2");
        other.prototype = component("m");
        other.transform = raised(z);
        document.definitions[0].occurrences.push(other.id.clone());
        document.occurrences.push(other);
        document
            .sketch_components
            .insert(line_sketch(), component("m"));
        document.records.design_construction_operand_groups[1] =
            group(1, 110, &[102, 199], DesignOperandRole::ROLE_0X5);
        document.records.design_parameter_scopes[0]
            .operand_places
            .remove(0);
        let stated = document.stated();
        let FeatureOperation::Sweep(sweep) = &stated.operation else {
            panic!("expected a sweep")
        };
        assert!(picks(&sweep.path).iter().all(|pick| pick.context.is_none()));
        assert_eq!(stated.lost(HOLDER), charged, "{z}: {:?}", stated.losses);
    }
}
