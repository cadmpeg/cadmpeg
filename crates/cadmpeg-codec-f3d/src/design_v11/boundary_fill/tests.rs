// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroU32;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::ops::surface::BoundaryFill;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::selection::{Anchor, Picks};

use crate::design_v11::body::tests::{group, names, scope, Document, Stated};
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

fn tools() -> DesignConstructionOperandGroup {
    group(0, 100, &[101, 102], DesignOperandRole::BODIES_A)
}

fn operands(cells: Vec<Option<NonZeroU32>>) -> DesignBoundaryFillOperands {
    DesignBoundaryFillOperands {
        body_groups: vec![NonZeroU32::new(100)],
        plane_tools: vec![NonZeroU32::new(120)],
        settings: NonZeroU32::new(130).unwrap(),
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
        [tools()],
    );
    assert!(stated.lost("the target bodies"));
    let fill = fill(&stated);
    assert_eq!(names(&fill.tools), [101, 102, 120]);
    assert_eq!(
        fill.cells.iter().map(names).collect::<Vec<_>>(),
        [[140], [141]]
    );
    assert_eq!(fill.tools_after, Some(ToolDisposition::Consumed));
    assert_eq!(fill.merge, Some(Dimension::Literal(false)));
    assert_eq!(
        fill.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::unread(Anchor::Input)),
        })
    );
}

#[test]
fn a_fill_of_body_regions_states_a_cell_for_each_group() {
    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 4,
            operands: None,
        }),
        [
            tools(),
            group(3, 110, &[111], DesignOperandRole::ROLE_0X5),
            group(5, 112, &[113], DesignOperandRole::ROLE_0X5),
        ],
    );
    assert!(stated.complete());
    let fill = fill(&stated);
    assert_eq!(names(&fill.tools), [101, 102]);
    assert_eq!(
        fill.cells.iter().map(names).collect::<Vec<_>>(),
        [[111], [113]]
    );
    assert_eq!(fill.boolean, Some(Boolean::NewBody));
    assert_eq!(fill.tools_after, None);
}

#[test]
fn an_operand_of_a_fill_that_is_not_read_is_named() {
    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 4,
            operands: Some(operands(vec![NonZeroU32::new(140), None])),
        }),
        [tools()],
    );
    assert!(!stated.marked);
    assert!(stated.lost("a cell"));
    assert_eq!(fill(&stated).cells[1].picks, Picks::Unread);

    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 9,
            operands: Some(operands(vec![NonZeroU32::new(140)])),
        }),
        [tools()],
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
