//! Spatial-point marker and geometry-layout tests.

use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputClass, FeatureInputOperand, FeatureInputOperandKind, FeatureInputScalar,
    FeatureInputScalarRole,
};
use crate::resolved_features::markers::reference_cells;
use crate::resolved_features::markers::relation_bindings;
use crate::test_support::records::input_class;

/// An operand of `kind` on entity `entity_index`, with no reference.
fn bare_operand(kind: FeatureInputOperandKind, entity_index: u16) -> FeatureInputOperand {
    FeatureInputOperand {
        offset: 0,
        reference_ref: String::new(),
        kind,
        entity_index,
        entity_ref: None,
    }
}

/// The driving scalar `"scalar"` of the lane `"lane"` and the feature `feature`
/// at `offset`, of value `1`.
fn binding_scalar(
    feature: &str,
    offset: u64,
    operands: Vec<FeatureInputOperand>,
) -> FeatureInputScalar {
    FeatureInputScalar {
        id: "scalar".into(),
        parent: "lane".into(),
        feature_ref: Some(feature.into()),
        ordinal: 0,
        offset,
        object_id: Some(1),
        name: "name".into(),
        value: Some(cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite test scalar")),
        role: FeatureInputScalarRole::Driving,
        operands,
        archive_class: None,
        archive_object_id: None,
    }
}

#[test]
fn reference_cells_bind_reused_lane_local_tokens_to_their_declared_class() {
    let parent = "sldprt:feature-input:resolved-features#synthetic";
    let kind = FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x81d5).unwrap());
    let reference = |offset| FeatureInputOperand {
        offset,
        reference_ref: format!("sldprt:feature-input:reference#synthetic:{offset}"),
        kind,
        entity_index: 0,
        entity_ref: None,
    };
    let scalars = [FeatureInputScalar {
        id: "scalar".into(),
        parent: parent.into(),
        feature_ref: None,
        ordinal: 0,
        offset: 100,
        object_id: Some(1),
        name: "name".into(),
        value: Some(cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite test scalar")),
        role: FeatureInputScalarRole::Driving,
        operands: vec![reference(143), reference(287)],
        archive_class: None,
        archive_object_id: None,
    }];
    let classes = [FeatureInputClass {
        id: "sldprt:feature-input:class#synthetic:155".into(),
        parent: parent.into(),
        ordinal: 0,
        offset: 155,
        name: "sgEntHandle".into(),
    }];

    let references = reference_cells(&scalars, &classes).unwrap();

    assert_eq!(references.len(), 2);
    assert!(references
        .iter()
        .all(|reference| { reference.class_ref.as_deref() == Some(classes[0].id.as_str()) }));

    let mut ambiguous_classes = classes.to_vec();
    ambiguous_classes.push(FeatureInputClass {
        id: "sldprt:feature-input:class#synthetic:299".into(),
        parent: parent.into(),
        ordinal: 1,
        offset: 299,
        name: "sgArcHandle".into(),
    });
    assert!(reference_cells(&scalars, &ambiguous_classes)
        .unwrap()
        .iter()
        .all(|reference| reference.class_ref.is_none()));
}

#[test]
fn relation_binding_requires_family_operand_signature() {
    let class = input_class("class", "lane", 10, "sgLLDist");
    let scalar = |kind| {
        binding_scalar(
            "sketch",
            20,
            vec![bare_operand(kind, 0), bare_operand(kind, 1)],
        )
    };

    assert_eq!(
        relation_bindings(
            "lane",
            std::slice::from_ref(&class),
            &[scalar(FeatureInputOperandKind::E1)],
            &[],
        )
        .unwrap()
        .len(),
        1
    );
    assert!(relation_bindings(
        "lane",
        &[class],
        &[scalar(FeatureInputOperandKind::Native(
            NativeOperandTag::TAG_8DDA
        ))],
        &[],
    )
    .unwrap()
    .is_empty());
}

#[test]
fn relation_binding_with_ambiguous_declarations_is_withheld() {
    let class =
        |offset: u64, name: &str| input_class(&format!("class-{offset}"), "lane", offset, name);
    let scalar = binding_scalar(
        "sketch",
        30,
        vec![
            bare_operand(
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                0,
            ),
            bare_operand(
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                1,
            ),
        ],
    );

    assert!(relation_bindings(
        "lane",
        &[class(10, "sgPntPntDist"), class(20, "sgPntPntVertDist")],
        &[scalar],
        &[],
    )
    .unwrap()
    .is_empty());
}

#[test]
fn scoped_relation_binding_does_not_cross_feature_interval() {
    let class = input_class("class", "lane", 10, "sgPntPntDist");
    let scalar = binding_scalar(
        "second",
        120,
        vec![
            bare_operand(
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                0,
            ),
            bare_operand(
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                1,
            ),
        ],
    );

    assert!(relation_bindings(
        "lane",
        &[class],
        &[scalar],
        &[(0, Some(100), "first".into()), (100, None, "second".into())]
    )
    .unwrap()
    .is_empty());
}

#[test]
fn reference_cells_index_classes_by_parent_and_offset() {
    const CELLS: u64 = 1 << 14;
    let parent = "sldprt:feature-input:resolved-features#synthetic";
    let kind = FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x81d5).unwrap());
    let cell_offset = |index: u64| 1_000 + index * 32;
    let operands = (0..CELLS)
        .map(|index| FeatureInputOperand {
            offset: cell_offset(index),
            reference_ref: format!("sldprt:feature-input:reference#synthetic:{index}"),
            kind,
            entity_index: 0,
            entity_ref: None,
        })
        .collect();
    let scalars = [FeatureInputScalar {
        id: "scalar".into(),
        parent: parent.into(),
        feature_ref: None,
        ordinal: 0,
        offset: 100,
        object_id: Some(1),
        name: "name".into(),
        value: Some(cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite test scalar")),
        role: FeatureInputScalarRole::Driving,
        operands,
        archive_class: None,
        archive_object_id: None,
    }];
    let class = |parent: &str, offset: u64, id: String| FeatureInputClass {
        id,
        parent: parent.into(),
        ordinal: 0,
        offset,
        name: "sgEntHandle".into(),
    };
    let mut classes = (0..CELLS)
        .map(|index| {
            class(
                parent,
                cell_offset(index) + 20,
                format!("undeclared-{index}"),
            )
        })
        .collect::<Vec<_>>();
    classes.push(class(parent, cell_offset(0) + 12, "declared".into()));
    classes.push(class(
        "other-lane",
        cell_offset(1) + 12,
        "other-lane".into(),
    ));

    let references = reference_cells(&scalars, &classes).unwrap();

    assert_eq!(references.len(), usize::try_from(CELLS).unwrap());
    assert!(references
        .iter()
        .all(|reference| reference.class_ref.as_deref() == Some("declared")));
}
