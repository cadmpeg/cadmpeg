// SPDX-License-Identifier: Apache-2.0
//! Datums, body tools and Sketch curves that a feature picks in another
//! component.

use super::mirror_plane_placement::{owner, placed_at, whole, with_part, PART_UUID, ROOT_UUID};
use super::split_sketch_tool::{in_spatial_sketch, with_sketch_lines};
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
    use cadmpeg_f3d_native::records::topology::body_recipe::DesignOperandOwner;

    let mut split = split_scope(false);
    split.product_owner = Some(owner(if in_part { PART_UUID } else { ROOT_UUID }));
    let document = Document::new([split]).groups([
        group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
        group(2, 102, &[103], DesignOperandRole::BODIES_A),
    ]);
    let document = with_part(document, in_part, places);
    with_body_tool(
        document,
        holder,
        DesignOperandOwner::Group {
            group_record_index: 100,
            group_member_ordinal: 0,
        },
    )
}

/// The body context of the component `uuid`.
fn body_context(uuid: &str) -> String {
    uuid.replacen("aaaaaaaa", "cccccccc", 1)
}

/// The document with the recipe of the tool 101, which names a body of the
/// component `holder`.
fn with_body_tool(
    mut document: Document,
    holder: &str,
    owner: cadmpeg_f3d_native::records::topology::body_recipe::DesignOperandOwner,
) -> Document {
    use cadmpeg_f3d_native::records::recipes::DesignComponentBodyContext;
    use cadmpeg_f3d_native::records::topology::body_recipe::{
        DesignBodyRecipeOperand, DesignComponentBody,
    };

    for space in &mut document.records.design_component_naming_spaces {
        let uuid = body_context(space.context_uuid.as_str());
        space.body_context = Some(DesignComponentBodyContext {
            definition_record_index: space.component_record_index + 1,
            uuid: uuid.try_into().unwrap(),
            uuid_offset: 0,
            blob_names: Vec::new(),
        });
    }
    let mut draft = crate::design::test_support::body_recipe_operand_draft(STREAM, SCOPE, 101);
    draft.context_id = body_context(holder).try_into().unwrap();
    draft.owner = owner;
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

/// A `Combine` in the part or in the root component, whose tool 101 is a body of
/// the component `holder` and has the operation record 100.
fn body_combine(in_part: bool, holder: &str, places: &[&str]) -> Document {
    use cadmpeg_f3d_native::records::feature::combine::{
        DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
        DesignCombineOperation, DesignCombineTools,
    };
    use cadmpeg_f3d_native::records::identity::ReferenceRun;
    use cadmpeg_f3d_native::records::topology::body_recipe::DesignOperandOwner;

    let mut combine = scope(DesignFeatureKind::Combine);
    combine
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![100, 101, 102, 103]);
            draft.frame_length = 200;
            draft.paired_byte_offset = 200;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let DesignScopePayloadMut::Combine(slot) = combine.payload_mut() else {
        panic!("combine scope")
    };
    slot.operation = Some(DesignCombineOperation {
        form: DesignCombineForm::OperandLists,
        operation: BooleanKind::Cut,
        operation_offset: 0,
        keep_tools: true,
        keep_tools_offset: 0,
        target_record_index: 103,
        target_body_node: None,
        tools: DesignCombineTools {
            first: DesignCombineBodySelection {
                record_index: 101,
                external_identity: None,
                legacy_external_identity: None,
                body_node: None,
            },
            additional: Vec::new(),
        },
        destination: DesignCombineDestination::default(),
        created_body_nodes: Vec::new(),
        consumed_body_nodes: Vec::new(),
    });
    combine.product_owner = Some(owner(if in_part { PART_UUID } else { ROOT_UUID }));
    let document = with_part(Document::new([combine]), in_part, places);
    let held = DesignOperandOwner::ScopeReference {
        scope_reference_ordinal: 1,
    };
    with_body_tool(document, holder, held)
}

/// The document with the locators of the tool: the occurrence of the part at
/// `own`, raised by `z` centimetres at the pick, and the component `named`.
fn combine_located(mut document: Document, own: &str, z: f64, named: &str) -> Document {
    use cadmpeg_f3d_native::records::feature::combine::DesignCombineToolPlaces;

    document.records.design_parameter_scopes[0].combine_tool_places =
        vec![DesignCombineToolPlaces {
            context_id: body_context(named).try_into().unwrap(),
            places: DesignProfilePlaces {
                group_record_index: 100,
                own: place(&[own], z),
                source: place(&[], 0.0),
            },
        }];
    document
}

fn combine_tool_context(stated: &Stated) -> Option<PickContext> {
    let FeatureOperation::Combine(combine) = &stated.operation else {
        panic!("expected a combine")
    };
    let [target] = picks(combine.target.as_ref().unwrap()) else {
        panic!("expected one target")
    };
    assert_eq!(target.context, None);
    let [pick] = picks(&combine.tools) else {
        panic!("expected one tool")
    };
    pick.context.clone()
}

/// Whether the loss of an earlier place at the pick is charged.
fn has_moved(stated: &Stated) -> bool {
    noted_with(
        stated,
        F3dLossCode::FeatureDesignOperandOmitted,
        "at the pick",
    )
}

#[test]
fn a_combine_names_the_component_of_a_tool_with_a_recipe() {
    for (in_part, holder, context) in [
        (true, ROOT_UUID, Some(from_root(Some("1")))),
        (
            false,
            PART_UUID,
            Some(PickContext::Occurrence(placed_at("1"))),
        ),
        (true, PART_UUID, None),
    ] {
        let stated = body_combine(in_part, holder, &["1"]).stated();
        assert_eq!(combine_tool_context(&stated), context, "{in_part}");
        assert!(!stated.noted(UNPLACED) && !has_moved(&stated), "{in_part}");
    }
}

#[test]
fn the_locators_of_a_combine_tool_give_its_occurrence_or_a_charge() {
    let twice = || body_combine(true, ROOT_UUID, &["1", "2"]);
    for (own, named, context) in [
        ("2", ROOT_UUID, Some(from_root(Some("2")))),
        ("9", ROOT_UUID, None),
        ("2", PART_UUID, None),
    ] {
        let stated = combine_located(twice(), own, 0.0, named).stated();
        assert_eq!(stated.noted(UNPLACED), context.is_none(), "{own} {named}");
        assert_eq!(combine_tool_context(&stated), context, "{own} {named}");
    }
}

#[test]
fn a_combine_whose_component_moved_since_the_pick_of_its_tool_is_charged() {
    for (z, moved) in [(10.0, false), (30.0, true)] {
        let document = body_combine(true, ROOT_UUID, &["1"]);
        let mut document = combine_located(document, "1", 1.0, ROOT_UUID);
        document.occurrences[0].transform = raised(z);
        let stated = document.stated();
        assert_eq!(combine_tool_context(&stated), Some(from_root(Some("1"))));
        assert!(!stated.noted(UNPLACED), "{z}");
        assert_eq!(has_moved(&stated), moved, "{z}: {:?}", stated.losses);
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
    let splits: [fn(f64, f64) -> Document; 2] = [line_split, |picked, z| {
        in_spatial_sketch(line_split(picked, z))
    }];
    for split in splits {
        for (picked, z, has_context, kept) in [
            (1.0, 10.0, true, None),
            (1.0, 30.0, true, Some(-10.0)),
            (0.0, 0.0, false, None),
            (0.0, 30.0, true, Some(0.0)),
        ] {
            let stated = split(picked, z).stated();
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
}

/// The second locator names the root component, and the Sketch belongs to
/// another component.
#[test]
fn a_split_whose_sketch_has_another_owner_than_its_locator_is_charged() {
    use cadmpeg_ir::design::ids::SketchId;

    for (picked, now, z, charged) in [
        (0.0, 0.0, 0.0, false),
        (1.0, 10.0, 0.0, true),
        (1.0, 10.0, 5.0, true),
    ] {
        let mut document = line_split(picked, now);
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
        assert_eq!(
            stated.lost(HOLDER),
            charged,
            "{picked} {z}: {:?}",
            stated.losses
        );
    }
}
