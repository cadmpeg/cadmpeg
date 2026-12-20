// SPDX-License-Identifier: Apache-2.0
use super::*;

fn shown_background_owners(two_sheets: bool) -> BTreeMap<u32, Vec<DrawingId>> {
    let mut background = drawing_sheet(10, 1, 0, "Background");
    background.body.splice(..4, 50_u32.to_le_bytes());
    let wrapper = Object {
        id: 20,
        form: 3,
        flags: 0,
        body: 10_u32.to_le_bytes().to_vec(),
    };
    let (bytes, map) = cluster_and_map(&[background, wrapper]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JBackgroundSheetWrapper",
        ],
        &[],
    ))
    .unwrap();
    let sheets = if two_sheets {
        vec![id(1), id(2)]
    } else {
        vec![id(1)]
    };
    background_owners(&cluster, &types, &BTreeMap::from([(20, sheets)]))
}

#[test]
fn background_wrapper_transfers_annotation_ownership() {
    let owners = shown_background_owners(false);
    assert_eq!(owners.get(&50), Some(&vec![id(1)]));
    let mut text = crate::test_support::drawing_text(50, false, "Note");
    text.form = 3;
    let (bytes, map) = cluster_and_map(&[text]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JTextBox",
        ],
        &[],
    ))
    .unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    annotations(
        &cluster,
        &types,
        [&BTreeMap::new(), &owners],
        &mut ir,
        &mut losses,
    );
    assert_eq!(ir.model.pmi.len(), 1);
    assert!(matches!(&presentation(&ir.model.pmi[0]).placement,
        Some(Placement::Drawing { on, .. }) if *on == id(1)));
    assert_eq!(charged(&losses, Loss::DrawingNoteUnread), 0);
}

#[test]
fn a_shared_background_states_its_text_on_each_sheet() {
    let owners = shown_background_owners(true);
    assert_eq!(owners.get(&50).unwrap().len(), 2);
    let mut text = crate::test_support::drawing_text(50, false, "Note");
    text.form = 3;
    let (bytes, map) = cluster_and_map(&[text]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(
        &[
            "JSheets Object",
            "JSheet Object",
            "CLSID_JSheetGroup",
            "CLSID_JTextBox",
        ],
        &[],
    ))
    .unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    annotations(
        &cluster,
        &types,
        [&BTreeMap::new(), &owners],
        &mut ir,
        &mut losses,
    );
    let sheets: Vec<_> = ir
        .model
        .pmi
        .iter()
        .filter_map(|annotation| match &presentation(annotation).placement {
            Some(Placement::Drawing { on, .. }) => Some(on.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(sheets, [id(1), id(2)]);
    assert_ne!(ir.model.pmi[0].id, ir.model.pmi[1].id);
    assert_eq!(charged(&losses, Loss::DrawingNoteUnread), 0);
}

#[test]
fn two_working_sheets_that_list_one_text_box_keep_it_counted() {
    let mut text = crate::test_support::drawing_text(50, false, "Note");
    text.form = 0;
    let (bytes, map) = cluster_and_map(&[text]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(&["CLSID_JTextBox"], &[])).unwrap();
    let direct = BTreeMap::from([(50, vec![id(1), id(2)])]);
    let background = BTreeMap::from([(50, vec![id(1)])]);
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    annotations(
        &cluster,
        &types,
        [&direct, &background],
        &mut ir,
        &mut losses,
    );
    assert!(ir.model.pmi.is_empty());
    assert_eq!(charged(&losses, Loss::DrawingNoteUnread), 1);
}

#[test]
fn direct_ownership_keeps_background_copies_without_duplicates() {
    let mut text = crate::test_support::drawing_text(50, false, "Note");
    text.form = 0;
    let (bytes, map) = cluster_and_map(&[text]);
    let map = SpaceMap::parse(&map).unwrap();
    let cluster = Cluster::parse(&bytes, &map).unwrap();
    let types = TypeTable::parse(&type_table(&["CLSID_JTextBox"], &[])).unwrap();
    let direct = BTreeMap::from([(50, vec![id(1)])]);
    let background = BTreeMap::from([(50, vec![id(1), id(2)])]);
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    annotations(
        &cluster,
        &types,
        [&direct, &background],
        &mut ir,
        &mut losses,
    );
    let sheets: Vec<_> = ir
        .model
        .pmi
        .iter()
        .map(|annotation| match &presentation(annotation).placement {
            Some(Placement::Drawing { on, .. }) => on.clone(),
            _ => panic!("expected a sheet placement"),
        })
        .collect();
    assert_eq!(sheets, [id(1), id(2)]);
    assert_ne!(ir.model.pmi[0].id, ir.model.pmi[1].id);
    assert_eq!(charged(&losses, Loss::DrawingAnnotationAssumed), 1);
    assert!(losses
        .iter()
        .any(|loss| loss.message.contains("assumed to show its background")));
    assert_eq!(charged(&losses, Loss::DrawingNoteUnread), 0);
}
