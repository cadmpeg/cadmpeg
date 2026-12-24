// SPDX-License-Identifier: Apache-2.0
//! Subassemblies below an occurrence: where their components stand, and the
//! components that a member of the parent assembly names.

use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::CadIr;

use super::assembly::{
    assembled_extent, assert_extent, assert_valid, count_loss, decode_with, definition, named,
    swap, twin_extent, Files, ASM_NESTED, SUB3, TOP_FLEX, TOP_NESTED_HIDDEN, TOP_TWO_SUBS,
};
use super::mate_operands::document;
use crate::loss::AlibreLossCode;

const SUB3_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/sub3.stp");
const TOP_FLEX_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/top_flex.stp");
const TOP_NESTED_HIDDEN_TWIN: &[u8] =
    include_bytes!("../../../../corpus/alibre/top_nested_hidden.stp");
const TOP_TWO_SUBS_TWIN: &[u8] = include_bytes!("../../../../corpus/alibre/top_two_subs.stp");

/// The member that `top_nested_hidden` hides: the first cylinder of `sub3`.
const HIDDEN: &str = "9900A340-590E-48C3-A1F3-5267C729AE71";
/// The member of `asm_nested` that names the cylinder of `asm_two`.
const TWO_LEVELS_DOWN: &str = "8B47C122-B7D9-441D-8F4C-0363B2485E8F";

/// The occurrence `name` that the definition of `outer` places.
fn below<'a>(ir: &'a CadIr, outer: &Occurrence, name: &str) -> &'a Occurrence {
    let inner = definition(ir, outer);
    ir.model
        .occurrences
        .iter()
        .find(|occurrence| {
            inner.occurrences.contains(&occurrence.id) && occurrence.name.as_deref() == Some(name)
        })
        .unwrap_or_else(|| panic!("no occurrence {name} below"))
}

#[test]
fn a_flexible_and_a_rigid_subassembly_place_their_components_as_the_step_exports_do() {
    // sub3: a box at the origin, and two cylinders at z 20, one of them at
    // x 30.
    let one = ([-10.0, -15.0, 0.0], [40.0, 15.0, 35.0]);
    // The second subassembly of top_two_subs, the flexible one, is at y 60.
    let two = ([-10.0, -15.0, 0.0], [40.0, 75.0, 35.0]);
    for (bytes, twin, expected, name) in [
        (SUB3, SUB3_TWIN, one, "sub3"),
        (TOP_FLEX, TOP_FLEX_TWIN, one, "top_flex"),
        (
            TOP_NESTED_HIDDEN,
            TOP_NESTED_HIDDEN_TWIN,
            one,
            "top_nested_hidden",
        ),
        (TOP_TWO_SUBS, TOP_TWO_SUBS_TWIN, two, "top_two_subs"),
    ] {
        let result = decode_with(bytes, &Files::corpus());
        assert_valid(&result, name);
        assert_extent(assembled_extent(result.ir(), |_| true), expected, name);
        assert_extent(
            twin_extent(twin, |_| true),
            expected,
            &format!("{name} twin"),
        );
    }
}

/// `top_nested_hidden` over `asm_nested`, which takes the name and the
/// document GUID of `sub3`, with the hidden member naming the cylinder of the
/// subassembly `asm_two` of `asm_nested`.
fn two_levels(files: Files) -> cadmpeg_ir::codec::DecodeResult {
    let nested = swap(ASM_NESTED, &document(ASM_NESTED), &document(SUB3));
    let top = swap(TOP_NESTED_HIDDEN, HIDDEN, TWO_LEVELS_DOWN);
    decode_with(&top, &files.replacing("sub3.AD_ASM", nested))
}

#[test]
fn a_member_two_levels_down_hides_its_component_and_not_the_subassembly_between() {
    let result = two_levels(Files::corpus());
    assert_valid(&result, "two levels");
    let ir = result.ir();
    let top = named(ir, "sub3<1>");
    let middle = below(ir, top, "asm_two<1>");
    let cylinder = below(ir, middle, "asm_cylinder<1>");
    let [hidden] = top.overrides.as_slice() else {
        panic!("one nested override, found {:?}", top.overrides);
    };
    assert_eq!(hidden.visible, Some(false));
    let steps = hidden
        .path
        .0
        .iter()
        .map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id,
            other => panic!("an occurrence of the document, found {other:?}"),
        })
        .collect::<Vec<&OccurrenceId>>();
    assert_eq!(steps, [&middle.id, &cylinder.id]);
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyNestedStateUnread),
        0
    );
}

#[test]
fn a_member_below_a_subassembly_that_does_not_decode_hides_nothing() {
    let files = Files::corpus().replacing("asm_two.AD_ASM", vec![0; 512]);
    let result = two_levels(files);
    assert_valid(&result, "two levels, one unread");
    assert!(named(result.ir(), "sub3<1>").overrides.is_empty());
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyNestedStateUnread),
        1
    );
}
