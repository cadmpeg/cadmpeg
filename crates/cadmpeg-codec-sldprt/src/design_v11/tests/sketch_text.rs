// SPDX-License-Identifier: Apache-2.0
//! A sketch text the design read holds: a `Text` entity with its anchor, and
//! the losses of the outlines, the anchor and the style it drops (§2.3).

use super::assert_sketch_stated;
use crate::loss::SldprtLossCode;

#[test]
fn a_sketch_text_is_stated_with_its_anchor_and_the_losses_of_what_it_drops() {
    use crate::design_read::sketches::{SketchText, SketchTextSize};
    use cadmpeg_ir::design::ops::sketch::{DefiningRole, EntityDefinition, EntityForm};

    const PLACED: &str = "sldprt:model:sketch-entity#test:text:1";
    const ON_PATH: &str = "sldprt:model:sketch-entity#test:text:2";
    let typed = assert_sketch_stated(
        |read| {
            let sketch = read.sketches[0].id.clone();
            let text = |id: &str, size, anchor| SketchText {
                id: cadmpeg_ir::design::ids::SketchEntityId::mint(id).unwrap(),
                sketch: sketch.clone(),
                content: "Label A".to_owned(),
                format: Some(("Font A".to_owned(), size)),
                anchor,
                path: None,
                outline: None,
            };
            read.sketch_texts.push(text(
                PLACED,
                SketchTextSize::CapHeight(cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap()),
                Some(cadmpeg_ir::math::Point2::new(3.0, 4.0)),
            ));
            read.sketch_texts.push(text(
                ON_PATH,
                SketchTextSize::Points(12.try_into().unwrap()),
                None,
            ));
        },
        SldprtLossCode::DesignSketchTextOutlineDropped,
        PLACED,
    );
    let notes = typed.sketch_notes.notes();
    let note = |code: SldprtLossCode| {
        notes
            .iter()
            .find(|note| note.code == code.kind())
            .unwrap_or_else(|| panic!("a {code:?} note: {notes:#?}"))
    };
    let outlines = note(SldprtLossCode::DesignSketchTextOutlineDropped);
    assert!(outlines.message.contains(ON_PATH), "{}", outlines.message);
    for code in [
        SldprtLossCode::DesignSketchTextUnplaced,
        SldprtLossCode::DesignSketchTextStyleUnread,
    ] {
        let message = &note(code).message;
        assert!(
            message.contains(ON_PATH) && !message.contains(PLACED),
            "{message}"
        );
    }
    let entities = &typed.sketches.entities;
    let placed = entities
        .iter()
        .find(|entity| entity.id.as_str() == PLACED)
        .unwrap();
    assert!(matches!(
        &placed.definition,
        EntityDefinition::Defined { form, solved: None }
            if matches!(form.as_ref(), EntityForm::Text(_))
    ));
    let anchors = entities
        .iter()
        .filter(|entity| {
            entity
                .roles
                .iter()
                .any(|role| role.role == DefiningRole::Anchor)
        })
        .map(|entity| entity.roles[0].of.as_str())
        .collect::<Vec<_>>();
    assert_eq!(anchors, [PLACED]);
}
