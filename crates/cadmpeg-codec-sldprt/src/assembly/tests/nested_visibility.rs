// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::selection::StepRef;

use super::flexible::two_instances_of_one_part;
use super::{ctx, named_block, synthetic_scan};
use crate::assembly::AssemblyProjection;
use crate::loss::SldprtLossCode;

const HIDDEN: u32 = 1;
const SHOWN: u32 = 2;
/// The indices that [`manager`] gives to its first list's objects.
const FEATURE_CLASS: u16 = 9;
const FIRST_COMPONENT: u16 = 10;
const NAME_CLASS: u16 = 11;
const DOCUMENT_PATH: u16 = 12;
const DOCUMENT_TITLE: u16 = 13;

fn declared(class: &str) -> Vec<u8> {
    let length = u8::try_from(class.len()).unwrap();
    [&[0xff, 0xff, 1, 0, length, 0], class.as_bytes()].concat()
}

fn tag(class: u16) -> Vec<u8> {
    (class | 0x8000).to_le_bytes().to_vec()
}

fn text(value: &str) -> Vec<u8> {
    let units = value.encode_utf16().collect::<Vec<_>>();
    let mut bytes = vec![0xff, 0xfe, 0xff, u8::try_from(units.len()).unwrap()];
    bytes.extend(units.into_iter().flat_map(u16::to_le_bytes));
    bytes
}

fn words(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// The fields of a component after its document names, with the number of
/// strings that one version of the format has.
fn component(strings: usize, name: &str) -> Vec<u8> {
    let several = if strings == 4 {
        [text("").repeat(3), vec![0], text("")].concat()
    } else {
        text("").repeat(strings)
    };
    [
        vec![3, 0, 0, 0xb9, 0xab, 0x2f, 0x6b],
        several,
        vec![0xff; 4],
        vec![0],
        words(&[24]),
        tag(NAME_CLASS),
        text(name),
        vec![0; 2],
        vec![0xff; 4],
        vec![0; 4],
        text(""),
        vec![0xff; 4],
        words(&[203]),
    ]
    .concat()
}

/// A configuration manager section that shows `Sub-1` and gives `state` to the
/// component `inner` inside the component with the index `outer`.
fn manager(strings: usize, state: u32, outer: u16, inner: &str) -> Vec<u8> {
    [
        declared("moConfiguration_c"),
        declared("moConfigObject_c"),
        declared("moConfig_c"),
        words(&[SHOWN, 1, 1, 0, 2]),
        declared("moExtFeatureList_c"),
        words(&[1]),
        declared("moExtFeature_c"),
        declared("moCStringHandle_c"),
        text(""),
        tag(NAME_CLASS),
        text("Assem1"),
        component(strings, "Sub-1"),
        vec![0; 9],
        tag(5),
        words(&[state, 1, 0, 0, 2]),
        tag(7),
        words(&[2]),
        outer.to_le_bytes().to_vec(),
        tag(FEATURE_CLASS),
        DOCUMENT_PATH.to_le_bytes().to_vec(),
        DOCUMENT_TITLE.to_le_bytes().to_vec(),
        component(strings, inner),
        vec![0; 9],
    ]
    .concat()
}

/// The assembly with `Sub-1`, whose own document states `hidden` of its `Pin-1`.
fn read(manager: Vec<u8>, hidden: &str) -> AssemblyProjection {
    read_all(vec![manager], hidden)
}

fn read_all(managers: Vec<Vec<u8>>, hidden: &str) -> AssemblyProjection {
    let tree = two_instances_of_one_part("0", "").replace(
        r#"<swReference id="14" "#,
        &format!(r#"<swReference id="14" swHidden="{hidden}" "#),
    );
    let managers = managers
        .into_iter()
        .map(|manager| named_block("Contents/CMgr", manager));
    let tree = named_block(crate::assembly::TREE_SECTION, tree.into_bytes());
    let blocks = std::iter::once(tree).chain(managers).collect();
    crate::assembly::read(&ctx(), &synthetic_scan(blocks, Vec::new()))
        .expect("read")
        .expect("an assembly document")
}

/// Each override: the occurrence that holds it, its path, and its visibility.
fn overrides(assembly: &AssemblyProjection) -> Vec<(String, Vec<String>, Option<bool>)> {
    let step = |step: &StepRef| match step {
        StepRef::Occurrence(id) => id.to_string(),
        StepRef::Native(native) => panic!("{native:?}"),
    };
    assembly
        .occurrences
        .iter()
        .flat_map(|outer| {
            outer.overrides.iter().map(move |entry| {
                let path = entry.path.0.iter().map(|at| step(&at.occurrence));
                (outer.id.to_string(), path.collect(), entry.visible)
            })
        })
        .collect()
}

fn unresolved(assembly: &AssemblyProjection) -> usize {
    let code = SldprtLossCode::AssemblyNestedVisibilityNotTransferred.kind();
    let losses = assembly.losses.iter();
    losses.filter(|loss| loss.code == code).count()
}

#[test]
fn the_choice_for_a_component_of_a_sub_assembly_is_an_override() {
    for strings in [1, 2, 4] {
        for (own, state, visible) in [("NO", HIDDEN, false), ("YES", SHOWN, true)] {
            let assembly = read(manager(strings, state, FIRST_COMPONENT, "Pin-1"), own);
            assert_eq!(
                overrides(&assembly),
                [(
                    "sldprt:assembly:occurrence#10".to_owned(),
                    vec!["sldprt:assembly:occurrence#14".to_owned()],
                    Some(visible)
                )],
                "{strings} {own}"
            );
            assert_eq!(unresolved(&assembly), 0);
        }
    }
}

#[test]
fn a_choice_that_changes_nothing_states_no_override() {
    let assembly = read(manager(4, SHOWN, FIRST_COMPONENT, "Pin-1"), "NO");
    assert!(overrides(&assembly).is_empty());
    assert_eq!(unresolved(&assembly), 0);
}

#[test]
fn a_reference_that_leads_elsewhere_keeps_every_choice_out_and_is_reported() {
    let assembly = read(manager(4, HIDDEN, DOCUMENT_PATH, "Pin-1"), "NO");
    assert!(overrides(&assembly).is_empty());
    assert_eq!(unresolved(&assembly), 1);
}

#[test]
fn a_component_that_the_tree_does_not_place_is_reported() {
    let assembly = read(manager(4, HIDDEN, FIRST_COMPONENT, "Pin-9"), "NO");
    assert!(overrides(&assembly).is_empty());
    assert_eq!(unresolved(&assembly), 1);
}

#[test]
fn the_choices_of_two_sections_that_differ_are_reported() {
    let hidden = manager(4, HIDDEN, FIRST_COMPONENT, "Pin-1");
    let shown = manager(4, SHOWN, FIRST_COMPONENT, "Pin-1");
    for managers in [[hidden.clone(), shown.clone()], [shown, hidden]] {
        let assembly = read_all(managers.to_vec(), "NO");
        assert!(overrides(&assembly).is_empty());
        assert_eq!(unresolved(&assembly), 1);
    }
}

/// The section of [`manager`] with `before` in front of the list of the nested
/// component.
fn manager_with(state: u32, before: &[u8]) -> Vec<u8> {
    let list = [tag(7), words(&[2])].concat();
    let whole = manager(4, state, FIRST_COMPONENT, "Pin-1");
    let at = whole
        .windows(list.len())
        .position(|window| window == list)
        .expect("the nested list");
    [&whole[..at], before, &whole[at..]].concat()
}

#[test]
fn a_list_of_a_sub_assembly_component_takes_no_state_from_another_component() {
    // The state is neither hidden nor shown, so no object is found for it.
    let assembly = read(manager(4, 3, FIRST_COMPONENT, "Pin-1"), "NO");
    assert!(overrides(&assembly).is_empty());
    assert_eq!(unresolved(&assembly), 1);

    // The list belongs to a reference to an edge, and not to the state.
    let edge = manager_with(HIDDEN, &declared("moCompEdge_c"));
    let assembly = read(edge, "NO");
    assert!(overrides(&assembly).is_empty());
    assert_eq!(unresolved(&assembly), 1);
}

#[test]
fn the_objects_of_a_reference_chain_keep_the_state_for_the_list() {
    let chain = [declared("moContextChainComponent_c"), vec![0; 4]].concat();
    let assembly = read(manager_with(HIDDEN, &chain), "NO");
    let visible = overrides(&assembly)
        .into_iter()
        .map(|(.., visible)| visible);
    assert_eq!(visible.collect::<Vec<_>>(), [Some(false)]);
    assert_eq!(unresolved(&assembly), 0);
}
