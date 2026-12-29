// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroU32;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::surface::BoundaryFill;
use cadmpeg_ir::design::options::{Boolean, NativeOption};

use crate::design_v11::body::tests::{
    datum, entity, group, names, noted_with, picks, scope, state, work_plane, Document, Stated,
};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::boundary_fill::{
    DesignBoundaryFill, DesignBoundaryFillOperands, DesignBoundaryFillRemoval,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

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
    assert!(!charged(100));
    assert!(!charged(140));
}

#[test]
fn an_unknown_operation_word_is_kept_as_a_native_option() {
    let stated = filled(
        Some(DesignBoundaryFill {
            operation_word: 5,
            operands: Some(operands(vec![NonZeroU32::new(140)])),
        }),
        tools(),
    );
    assert_eq!(
        fill(&stated)
            .source_settings
            .get(&cadmpeg_ir::codec_name!("f3d:operation")),
        Some(&NativeOption::Integer(Dimension::Literal(5)))
    );
    assert!(stated.noted(F3dLossCode::FeatureDesignOperandNative));
}
