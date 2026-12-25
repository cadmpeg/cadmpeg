// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroU32;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::surface::BoundaryFill;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOption, Targets};
use cadmpeg_ir::design::selection::{Anchor, Picks};

use crate::design_v11::body::tests::{
    datum, entity, group, names, noted_with, picks, scope, state, work_plane, Document, Stated,
};
use crate::loss::F3dLossCode;
use crate::records::feature::boundary_fill::{
    DesignBoundaryFill, DesignBoundaryFillOperands, DesignBoundaryFillRemoval,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

fn filled(
    prefix: Option<DesignBoundaryFill>,
    groups: impl IntoIterator<Item = DesignConstructionOperandGroup>,
) -> Stated {
    let mut scope = scope(DesignFeatureKind::BoundaryFill);
    if let DesignScopePayloadMut::BoundaryFill(stored) = scope.payload_mut() {
        stored.prefix = prefix;
    }
    Document::new([scope]).groups(groups).stated()
}

fn fill(stated: &Stated) -> &BoundaryFill {
    let FeatureOperation::BoundaryFill(fill) = &stated.operation else {
        panic!("expected a boundary fill")
    };
    fill
}

/// The groups of two body tools and of the plane tool, in reference order.
fn tools() -> [DesignConstructionOperandGroup; 3] {
    [
        group(0, 100, &[101], DesignOperandRole::ROLE_0X5),
        group(2, 110, &[111], DesignOperandRole::ROLE_0X5),
        group(4, 120, &[121], DesignOperandRole::BODIES_A),
    ]
}

fn operands(cells: Vec<Option<NonZeroU32>>) -> DesignBoundaryFillOperands {
    DesignBoundaryFillOperands {
        body_groups: vec![NonZeroU32::new(100), NonZeroU32::new(110)],
        plane_tools: vec![NonZeroU32::new(120)],
        settings: NonZeroU32::new(150).unwrap(),
        cells,
        removal: Some(DesignBoundaryFillRemoval {
            references: [Vec::new(), Vec::new()],
            remove_tools: true,
        }),
        suffix: Vec::new().into(),
    }
}

#[test]
fn a_fill_states_its_body_and_plane_tools_and_the_cells_of_its_list() {
    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 2,
            operands: Some(operands(vec![NonZeroU32::new(140), NonZeroU32::new(141)])),
        }),
        tools(),
    );
    assert!(stated.lost("the target bodies"));
    assert!(stated.native("cells"));
    assert!(!stated.noted(F3dLossCode::FeatureBoundaryFillToolsAssumed));
    let fill = fill(&stated);
    assert_eq!(names(&fill.tools), [101, 111, 121]);
    assert_eq!(
        fill.cells.iter().map(names).collect::<Vec<_>>(),
        [[140], [141]]
    );
    assert_eq!(fill.tools_after, Some(ToolDisposition::Consumed));
    assert_eq!(fill.merge, Some(Dimension::Literal(true)));
    assert_eq!(
        fill.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::unread(Anchor::Input)),
        })
    );
}

#[test]
fn a_fill_joined_to_no_body_makes_a_new_body() {
    let mut scope = scope(DesignFeatureKind::BoundaryFill);
    if let DesignScopePayloadMut::BoundaryFill(stored) = scope.payload_mut() {
        stored.prefix = Some(DesignBoundaryFill {
            operation_word: 1,
            operands: Some(operands(vec![NonZeroU32::new(140)])),
        });
    }
    scope.input_states = vec![state(4, Vec::new())];
    let stated = Document::new([scope]).groups(tools()).stated();
    assert!(!stated.lost("the target bodies"));
    let fill = fill(&stated);
    assert_eq!(fill.boolean, Some(Boolean::NewBody));
    assert_eq!(
        fill.source_settings[&cadmpeg_ir::codec_name!("f3d:operation")],
        NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!("join")))
    );
}

#[test]
fn a_plane_tool_is_the_work_plane_that_the_member_of_its_group_names() {
    let mut scope = scope(DesignFeatureKind::BoundaryFill);
    if let DesignScopePayloadMut::BoundaryFill(stored) = scope.payload_mut() {
        stored.prefix = Some(DesignBoundaryFill {
            operation_word: 4,
            operands: Some(operands(vec![NonZeroU32::new(140)])),
        });
    }
    let plane = work_plane(40);
    let target = datum(&plane);
    let stated = Document::new([scope, plane])
        .groups(tools())
        .entities([entity(121, 39, None)])
        .stated();
    let tools = picks(&fill(&stated).tools);
    assert_eq!(tools.iter().filter(|pick| pick.target == target).count(), 1);
}

#[test]
fn the_groups_of_a_fill_with_unread_lists_are_assumed_tools_and_no_cells() {
    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 4,
            operands: None,
        }),
        tools(),
    );
    assert!(stated.noted(F3dLossCode::FeatureBoundaryFillToolsAssumed));
    assert!(stated.lost("the cells"));
    let fill = fill(&stated);
    assert_eq!(names(&fill.tools), [101, 111, 121]);
    assert_eq!(fill.cells.len(), 1);
    assert_eq!(fill.cells[0].picks, Picks::Unread);
    assert_eq!(fill.merge, None);
    assert_eq!(fill.boolean, Some(Boolean::NewBody));
    assert_eq!(fill.tools_after, None);
}

#[test]
fn a_group_that_no_list_names_is_an_assumed_tool() {
    let [body, other, plane] = tools();
    let unlisted = group(6, 130, &[131, 132], DesignOperandRole::BODIES_A);
    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 4,
            operands: Some(operands(vec![NonZeroU32::new(140)])),
        }),
        [body, other, plane, unlisted],
    );
    assert!(noted_with(
        &stated,
        F3dLossCode::FeatureBoundaryFillToolsAssumed,
        "[130]"
    ));
    let fill = fill(&stated);
    assert_eq!(names(&fill.tools), [101, 111, 121, 131, 132]);
    assert_eq!(fill.cells.iter().map(names).collect::<Vec<_>>(), [[140]]);
}

#[test]
fn a_null_slot_of_a_tool_list_is_named() {
    for body in [true, false] {
        let mut operands = operands(vec![NonZeroU32::new(140)]);
        let (list, operand) = if body {
            (&mut operands.body_groups, "a body tool")
        } else {
            (&mut operands.plane_tools, "a plane tool")
        };
        list.push(None);
        let stated = filled(
            Some(DesignBoundaryFill {
                operation_word: 4,
                operands: Some(operands),
            }),
            tools(),
        );
        assert!(stated.lost(operand));
        assert_eq!(names(&fill(&stated).tools), [101, 111, 121]);
    }
}

#[test]
fn an_operand_of_a_fill_that_is_not_read_is_named() {
    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 4,
            operands: Some(operands(vec![NonZeroU32::new(140), None])),
        }),
        tools(),
    );
    assert!(!stated.marked);
    assert!(stated.lost("a cell"));
    assert_eq!(fill(&stated).cells[1].picks, Picks::Unread);

    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 9,
            operands: Some(operands(vec![NonZeroU32::new(140)])),
        }),
        tools(),
    );
    assert!(stated.marked);
    assert!(stated.lost("the result operation"));

    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 4,
            operands: None,
        }),
        [],
    );
    assert!(!stated.marked);
    assert!(stated.lost("the tools, the cells"));
}

#[test]
fn a_record_that_the_removal_lists_alone_name_is_charged() {
    let charged = |record: u32| {
        let mut lists = operands(vec![NonZeroU32::new(140)]);
        lists.removal = Some(DesignBoundaryFillRemoval {
            references: [vec![None], vec![NonZeroU32::new(record)]],
            remove_tools: false,
        });
        let stated = filled(
            Some(DesignBoundaryFill {
                operation_word: 4,
                operands: Some(lists),
            }),
            tools(),
        );
        assert_eq!(names(&fill(&stated).tools), [101, 111, 121]);
        noted_with(
            &stated,
            F3dLossCode::FeatureBoundaryFillToolsAssumed,
            "name the records",
        )
    };
    assert!(charged(170));
    // The fill states record 100 as a body tool and record 140 as a cell.
    assert!(!charged(100));
    assert!(!charged(140));
}
