// SPDX-License-Identifier: Apache-2.0

use super::*;

fn dimension(owner: u32) -> PmiAnnotation {
    PmiAnnotation::new(
        PmiId::try_from(format!("creo:annotation:pmi#219:{owner}")).expect("id"),
        Vec::new(),
        PmiDefinition::Dimension(
            cadmpeg_ir::pmi::PmiDimension::admit(
                cadmpeg_ir::pmi::PmiDimensionKind::Linear,
                cadmpeg_ir::pmi::PmiValue::new(3.0, cadmpeg_ir::pmi::PmiQuantity::Length),
                None,
            )
            .expect("dimension"),
        ),
    )
}

#[test]
fn reference_tokens_need_complete_unsigned_numbers_and_a_boundary() {
    assert_eq!(dimension_references("4X &ad11 X &ad12", false), [11, 12]);
    assert_eq!(dimension_references("{0:&ad11} / &ad12", true), [11]);
    for text in ["&ad", "&ad-1", "&ad11x", "&ad12_foo", "&ad4294967296"] {
        assert!(dimension_references(text, false).is_empty(), "{text}");
    }
}

#[test]
fn slots_are_scoped_by_section_and_annotation_type_and_ambiguity_is_refused() {
    let element = |owner, slot, kind| {
        Some(Element {
            owner,
            owner_type: 219,
            annotation: Some(slot),
            annotation_type: Some(kind),
        })
    };
    let tables = [
        (
            "BasFullData",
            vec![
                element(9, 11, 8),
                element(10, 11, 0xdc),
                element(11, 11, 0x20),
                element(12, 12, 8),
                element(13, 12, 8),
            ],
        ),
        ("FullMData", vec![element(14, 11, 8)]),
    ];
    let slots = DimensionSlots::new(
        &tables,
        &[dimension(9), dimension(12), dimension(13), dimension(14)],
    );
    assert_eq!(
        slots.at("BasFullData", 11).map(PmiId::as_str),
        Some("creo:annotation:pmi#219:9")
    );
    assert_eq!(
        slots.at("FullMData", 11).map(PmiId::as_str),
        Some("creo:annotation:pmi#219:14")
    );
    assert_eq!(slots.at("BasFullData", 12), None);
    assert_eq!(slots.at("Notes", 11), None);
}
