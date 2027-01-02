// SPDX-License-Identifier: Apache-2.0
//! Datums, body tools and Sketch curves that a feature picks in another
//! component.

use super::mirror_plane_placement::{owner, placed_at, whole, with_part, PART_UUID, ROOT_UUID};
use super::split_sketch_tool::with_sketch_lines;
use super::*;
use crate::design_v11::extrude::tests::profile_place::{component, place, raised};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_ir::design::selection::PickContext;

const HOLDER: &str = "the component that holds a selection of the feature";
const UNPLACED: F3dLossCode = F3dLossCode::FeatureOccurrencePathUnresolved;

/// A `Split` in the part or in the root component, with a work plane that
/// `plane_owner` owns as its tool.
fn plane_split(in_part: bool, plane_owner: &str, places: &[&str]) -> Document {
    let mut split = split_scope(false);
    split.product_owner = Some(owner(if in_part { PART_UUID } else { ROOT_UUID }));
    let mut plane = work_plane(41);
    plane.product_owner = Some(owner(plane_owner));
    let document = Document::new([split, plane])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103], DesignOperandRole::BODIES_A),
        ])
        .entities([entity(101, 40, None)]);
    with_part(document, in_part, places)
}

/// The document with the locators of the tool group: the occurrence of the
/// part at `own`, raised by `z` centimetres at the pick, and the root component.
fn located(mut document: Document, own: &str, z: f64) -> Document {
    document.records.design_parameter_scopes[0].operand_places = vec![DesignProfilePlaces {
        group_record_index: 100,
        own: place(&[own], z),
        source: place(&[], 0.0),
    }];
    document
}

fn tool_pick(stated: &Stated) -> Picked {
    let FeatureOperation::Split(split) = &stated.operation else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        tools: SplitTool::Plane(plane),
        ..
    } = &split.mode
    else {
        panic!("expected a plane tool")
    };
    let [pick] = picks(reference(&plane.inputs[0])) else {
        panic!("expected one pick")
    };
    assert!(matches!(pick.target, PickTarget::Datum { .. }), "{pick:?}");
    pick.clone()
}

fn from_root(own: Option<&str>) -> PickContext {
    PickContext::InContext {
        assembly: whole(crate::tree::file_root_id()),
        own: own.map(placed_at),
        target: None,
    }
}

/// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
/// context names another one.
#[test]
fn a_split_names_the_component_of_its_work_plane() {
    for (in_part, plane_owner, context) in [
        (true, ROOT_UUID, Some(from_root(Some("1")))),
        (true, PART_UUID, None),
        (
            false,
            PART_UUID,
            Some(PickContext::Occurrence(placed_at("1"))),
        ),
        (false, ROOT_UUID, None),
    ] {
        let stated = plane_split(in_part, plane_owner, &["1"]).stated();
        assert_eq!(tool_pick(&stated).context, context, "{in_part}");
        assert!(!stated.noted(UNPLACED), "{in_part}");
    }
}

#[test]
fn the_locators_of_the_group_tell_two_occurrences_of_the_split_apart() {
    let twice = || plane_split(true, ROOT_UUID, &["1", "2"]);
    let stated = twice().stated();
    assert_eq!(tool_pick(&stated).context, Some(from_root(None)));
    assert!(stated.noted(UNPLACED));
    let stated = located(twice(), "2", 0.0).stated();
    assert_eq!(tool_pick(&stated).context, Some(from_root(Some("2"))));
    assert!(!stated.noted(UNPLACED) && !stated.lost(HOLDER));
}

#[test]
fn a_split_whose_component_moved_since_the_pick_of_its_plane_is_charged() {
    for (z, charged) in [(10.0, false), (30.0, true)] {
        let mut document = located(plane_split(true, ROOT_UUID, &["1"]), "1", 1.0);
        document.occurrences[0].transform = raised(z);
        let stated = document.stated();
        assert_eq!(
            tool_pick(&stated).context,
            Some(from_root(Some("1"))),
            "{z}"
        );
        assert_eq!(stated.lost(HOLDER), charged, "{z}: {:?}", stated.losses);
    }
}

/// The context gives the place of the plane also in a member of an archive,
/// where the locators alone do not.
#[test]
fn a_split_of_an_archive_member_that_states_its_component_places_its_plane() {
    for (z, charged) in [(10.0, false), (30.0, true)] {
        let mut document = located(plane_split(true, ROOT_UUID, &["1"]), "1", 1.0);
        document.occurrences[0].transform = raised(z);
        document.records.design_parameter_scopes[1].product_owner =
            Some(DesignScopeOwner::Document);
        let stated = document.in_archive().stating_component().stated();
        assert_eq!(
            tool_pick(&stated).context,
            Some(from_root(Some("1"))),
            "{z}"
        );
        assert_eq!(stated.lost(HOLDER), charged, "{z}: {:?}", stated.losses);
    }
}

/// A `Split` in the part or in the root component, with a body of the component
/// `holder` as its tool.
fn body_split(in_part: bool, holder: &str, places: &[&str]) -> Document {
    use cadmpeg_f3d_native::records::recipes::DesignComponentBodyContext;
    use cadmpeg_f3d_native::records::topology::body_recipe::{
        DesignBodyRecipeOperand, DesignComponentBody, DesignOperandOwner,
    };

    let mut split = split_scope(false);
    split.product_owner = Some(owner(if in_part { PART_UUID } else { ROOT_UUID }));
    let document = Document::new([split]).groups([
        group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
        group(2, 102, &[103], DesignOperandRole::BODIES_A),
    ]);
    let mut document = with_part(document, in_part, places);
    for space in &mut document.records.design_component_naming_spaces {
        let uuid = space
            .context_uuid
            .as_str()
            .replacen("aaaaaaaa", "cccccccc", 1);
        space.body_context = Some(DesignComponentBodyContext {
            definition_record_index: space.component_record_index + 1,
            uuid: uuid.try_into().unwrap(),
            uuid_offset: 0,
            blob_names: Vec::new(),
        });
    }
    let mut draft = crate::design::test_support::body_recipe_operand_draft(STREAM, SCOPE, 101);
    draft.context_id = holder
        .replacen("aaaaaaaa", "cccccccc", 1)
        .try_into()
        .unwrap();
    draft.owner = DesignOperandOwner::Group {
        group_record_index: 100,
        group_member_ordinal: 0,
    };
    let mut tool = DesignBodyRecipeOperand::try_new(draft).unwrap();
    tool.component_body = Some(DesignComponentBody {
        brep_source: "b.smbh".into(),
        slot: 5,
        named_by_node: false,
        named_by_chain: false,
    });
    document.records.design_body_recipe_operands.push(tool);
    document
}

fn body_tool_context(stated: &Stated) -> Option<PickContext> {
    let FeatureOperation::Split(split) = &stated.operation else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        targets,
        tools: SplitTool::Geometry { tools, .. },
        ..
    } = &split.mode
    else {
        panic!("expected a body tool")
    };
    let [target] = picks(targets.as_ref().unwrap()) else {
        panic!("expected one target")
    };
    assert_eq!(target.context, None);
    let [pick] = picks(tools) else {
        panic!("expected one tool")
    };
    pick.context.clone()
}

#[test]
fn a_split_names_the_component_of_its_body_tool() {
    for (in_part, holder, context) in [
        (true, ROOT_UUID, Some(from_root(Some("1")))),
        (
            false,
            PART_UUID,
            Some(PickContext::Occurrence(placed_at("1"))),
        ),
        (true, PART_UUID, None),
    ] {
        let stated = body_split(in_part, holder, &["1"]).stated();
        assert_eq!(body_tool_context(&stated), context, "{in_part}");
        assert!(!stated.noted(UNPLACED), "{in_part}");
    }
    let mut unread = body_split(true, ROOT_UUID, &["1"]);
    unread.records.design_body_recipe_operands[0].component_body = None;
    assert_eq!(body_tool_context(&unread.stated()), None);
}

#[test]
fn the_locators_of_a_body_tool_name_its_split_among_several_occurrences() {
    let twice = || body_split(true, ROOT_UUID, &["1", "2"]);
    for (own, context, unplaced) in [
        ("2", Some(from_root(Some("2"))), false),
        ("9", Some(from_root(None)), true),
    ] {
        let stated = located(twice(), own, 0.0).stated();
        assert_eq!(body_tool_context(&stated), context, "{own}");
        assert_eq!(stated.noted(UNPLACED), unplaced, "{own}");
    }
}

#[test]
fn a_split_whose_component_moved_since_the_pick_of_its_body_tool_is_charged() {
    for (z, charged) in [(10.0, false), (30.0, true)] {
        let mut document = located(body_split(true, ROOT_UUID, &["1"]), "1", 1.0);
        document.occurrences[0].transform = raised(z);
        let stated = document.stated();
        assert_eq!(body_tool_context(&stated), Some(from_root(Some("1"))));
        assert_eq!(stated.lost(HOLDER), charged, "{z}: {:?}", stated.losses);
    }
}

/// A `Split` in the part with two lines of a root Sketch as its tool. The part
/// was raised by `picked` centimetres at the pick and is by `z` millimetres now.
fn line_split(picked: f64, z: f64) -> Document {
    let mut split = split_scope(true);
    split.product_owner = Some(owner(PART_UUID));
    let document = Document::new([split]).groups([
        group(0, 100, &[101, 102], DesignOperandRole::ROLE_0X21),
        group(3, 103, &[104], DesignOperandRole::BODIES_A),
    ]);
    let document = with_part(with_sketch_lines(document), true, &["1"]);
    let mut document = located(document, "1", picked);
    document.occurrences[0].transform = raised(z);
    document
}

#[test]
fn a_split_names_the_component_of_its_sketch_lines() {
    use cadmpeg_ir::design::options::NativeOption;

    const KEPT: &str = "the placement of the component of the splitting tool at the pick";
    for (picked, z, has_context, kept) in [
        (1.0, 10.0, true, None),
        (1.0, 30.0, true, Some(-10.0)),
        (0.0, 0.0, false, None),
        (0.0, 30.0, true, Some(0.0)),
    ] {
        let stated = line_split(picked, z).stated();
        let FeatureOperation::Split(split) = &stated.operation else {
            panic!("expected a split")
        };
        let SplitMode::ByTools {
            tools: SplitTool::Geometry { tools, .. },
            ..
        } = &split.mode
        else {
            panic!("expected curves")
        };
        let context = has_context.then(|| from_root(Some("1")));
        assert_eq!(picks(tools).len(), 2);
        assert!(picks(tools).iter().all(|pick| pick.context == context));
        let mut options = split.native_options.iter();
        let height = options.find_map(|(name, option)| match option {
            NativeOption::Frame(frame) if name.as_str() == "f3d:ToolPlacement" => {
                Some(frame.origin.get().z)
            }
            _ => None,
        });
        assert_eq!(height, kept, "{picked} {z}");
        assert_eq!(stated.lost(KEPT), kept.is_some(), "{picked} {z}");
        assert!(!stated.lost(HOLDER), "{picked} {z}: {:?}", stated.losses);
    }
}

/// The second locator names the root component, and the Sketch belongs to a
/// component that stands away from it.
#[test]
fn a_split_whose_sketch_has_another_owner_than_its_locator_is_charged() {
    use cadmpeg_ir::design::ids::SketchId;

    for (z, charged) in [(0.0, false), (5.0, true)] {
        let mut document = line_split(1.0, 10.0);
        let mut held = document.occurrences[0].clone();
        held.id = occurrence("2");
        held.prototype = component("other");
        held.transform = raised(z);
        document.definitions[0].occurrences.push(held.id.clone());
        document.occurrences.push(held);
        document.sketch_components.insert(
            SketchId::mint("synthetic:test:sketch#tool").unwrap(),
            component("other"),
        );
        let stated = document.stated();
        let FeatureOperation::Split(split) = &stated.operation else {
            panic!("expected a split")
        };
        let SplitMode::ByTools {
            tools: SplitTool::Geometry { tools, .. },
            ..
        } = &split.mode
        else {
            panic!("expected curves")
        };
        assert!(picks(tools).iter().all(|pick| pick.context.is_none()));
        assert_eq!(stated.lost(HOLDER), charged, "{z}: {:?}", stated.losses);
    }
}
