// SPDX-License-Identifier: Apache-2.0
//! History note and configuration identity tests.

use crate::design_read::configurations::Configuration as ReadConfiguration;
use crate::history::project::project_notes;
use crate::history::tests::feature;
use crate::records::{Configuration, FeatureHistory};
use cadmpeg_ir::pmi::{PmiDefinition, PresentationForm};
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

#[test]
fn standalone_history_note_projects_as_presentation_not_feature() {
    let mut note = feature("sldprt:history:feature#7:3", Some("42"), 3);
    note.xml_tag = "Note".into();
    note.name = "Manufacturing note".into();
    note.kind = "Note".into();
    note.text = Some("REMOVE ALL BURRS\r\nBREAK EDGES\rDEGREASE".into());
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![note.clone()],
    };

    let notes = project_notes(std::slice::from_ref(&history)).expect("note projection");
    let [projected] = notes.as_slice() else {
        panic!("one note");
    };
    assert_eq!(projected.id.as_str(), "sldprt:history:note#7:3");
    assert_eq!(projected.name.as_deref(), Some("Manufacturing note"));
    assert_eq!(
        projected
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(note.id.as_str())
    );
    assert!(projected.targets.is_empty());
    let PmiDefinition::Presentation(presentation) = &projected.definition else {
        panic!("a presentation");
    };
    assert_eq!(presentation.form, Some(PresentationForm::Note));
    assert_eq!(
        presentation.text.as_deref(),
        Some("REMOVE ALL BURRS\nBREAK EDGES\nDEGREASE")
    );
    assert_eq!(presentation.placement, None);
}
#[test]
fn configuration_projection_preserves_writer_projection() {
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: vec![Configuration {
            id: "sldprt:history:configuration#name #% µ".into(),
            parent: "history".into(),
            ordinal: 1,
            source_index: Some(5),
            name: "Inspect".into(),
            material: Some("Steel".into()),
            properties: BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("Finish"),
                "Ground".into(),
            )]),
        }],
        features: Vec::new(),
    };
    let histories = [history];
    let projected = crate::configuration::read(&histories).expect("configuration projection");
    assert_eq!(
        projected,
        vec![ReadConfiguration {
            id: mint::<cadmpeg_ir::design::ids::ConfigurationId>(
                "sldprt:model:configuration#name%20%23%25%20µ"
            ),
            ordinal: 1,
            active: false,
            source_index: Some(5),
            name: Some("Inspect".into()),
            material: Some("Steel".into()),
            properties: BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("Finish"),
                "Ground".into()
            )]),
            bodies: None,
            native_ref: Some("sldprt:history:configuration#name #% µ".into()),
        }]
    );
    assert_eq!(
        projected[0].id.as_str(),
        "sldprt:model:configuration#name%20%23%25%20µ"
    );
}
#[test]
fn a_configuration_without_source_index_takes_its_keywords_id_as_index() {
    let configuration = |ordinal: u32, source_index, id: Option<&str>| Configuration {
        id: format!("sldprt:history:configuration#14:{ordinal}"),
        parent: "history".into(),
        ordinal,
        source_index,
        name: format!("Configuration {ordinal}"),
        material: None,
        properties: id
            .map(|id| (cadmpeg_core::nonblank_literal!("id"), id.to_owned()))
            .into_iter()
            .collect(),
    };
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: vec![
            configuration(0, None, Some("4")),
            configuration(1, Some(7), Some("7")),
            configuration(2, None, Some("x")),
            configuration(3, None, None),
        ],
        features: Vec::new(),
    };
    let projected = crate::configuration::read(&[history]).expect("configuration projection");
    assert_eq!(
        projected
            .iter()
            .map(|configuration| configuration.source_index)
            .collect::<Vec<_>>(),
        [Some(4), Some(7), None, None]
    );
}
