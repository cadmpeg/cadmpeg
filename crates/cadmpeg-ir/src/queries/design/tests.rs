// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use super::DesignRecords;
use crate::document::CadIr;
use crate::ids::BodyId;
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::provenance::ExternalDocument;
use crate::test_support::design::{document, id};

fn file_source() -> crate::provenance::SourceMeta {
    crate::provenance::SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(cadmpeg_core::dialect::DialectMatch::admitted(
            cadmpeg_core::dialect_id!("rhino:archive-80"),
        )),
        std::collections::BTreeMap::new(),
    )
}

#[test]
fn a_file_spans_its_unplaced_embedded_definitions_by_file_key() {
    let mut ir = document();
    ir.model.product_definitions[0].storage = Storage::File {
        document: ExternalDocument::document_id("part"),
        source: None,
    };
    for definition in [
        "test:design:definition#unplaced",
        "test:part@stream:definition#local",
        "test:other@stream:definition#foreign",
    ] {
        ir.model.product_definitions.push(ProductDefinition::new(
            definition.try_into().unwrap(),
            Storage::Embedded,
        ));
    }
    assert_eq!(
        *DesignRecords::new(&ir).spanned_definitions("test:design:definition#part"),
        BTreeSet::from([
            "test:design:definition#part",
            "test:design:definition#unplaced",
        ])
    );

    ir.model.product_definitions[0].storage = Storage::File {
        document: ExternalDocument::document_id("part"),
        source: Some(file_source()),
    };
    assert_eq!(
        *DesignRecords::new(&ir).spanned_definitions("test:design:definition#part"),
        BTreeSet::from([
            "test:design:definition#part",
            "test:part@stream:definition#local",
        ])
    );
}

#[test]
fn spanning_stops_at_another_scope_and_its_placed_definitions() {
    let mut ir = document();
    ir.model.product_definitions[0].storage = Storage::File {
        document: ExternalDocument::document_id("part"),
        source: None,
    };
    let mut other = ir.design.scopes[0].clone();
    other.definition = id("definition", "other");
    other.roots.clear();
    ir.design.scopes.push(other);
    ir.model.product_definitions.push(ProductDefinition {
        occurrences: vec![id("occurrence", "leaf")],
        ..ProductDefinition::new(id("definition", "other"), Storage::Embedded)
    });
    ir.model.product_definitions.push(ProductDefinition::new(
        id("definition", "leaf"),
        Storage::Embedded,
    ));
    ir.model.occurrences.push(Occurrence::new(
        id("occurrence", "leaf"),
        id("definition", "leaf"),
        None,
    ));
    assert_eq!(
        *DesignRecords::new(&ir).spanned_definitions("test:design:definition#part"),
        BTreeSet::from(["test:design:definition#part"])
    );
}

fn add_child_with_leaf(ir: &mut CadIr, storage: Storage) {
    ir.model.product_definitions[0]
        .occurrences
        .push(id("occurrence", "child"));
    ir.model.product_definitions.push(ProductDefinition {
        occurrences: vec![id("occurrence", "leaf")],
        ..ProductDefinition::new(id("definition", "child"), storage)
    });
    ir.model.product_definitions.push(ProductDefinition::new(
        id("definition", "leaf"),
        Storage::Embedded,
    ));
    for key in ["child", "leaf"] {
        ir.model.occurrences.push(Occurrence::new(
            id("occurrence", key),
            id("definition", key),
            None,
        ));
    }
}

#[test]
fn a_single_definition_scope_stops_at_file_and_external_children() {
    for storage in [
        Storage::File {
            document: ExternalDocument::document_id("child"),
            source: None,
        },
        Storage::External(ExternalDocument::path("child.f3d")),
    ] {
        let mut ir = document();
        add_child_with_leaf(&mut ir, storage);
        assert_eq!(
            *DesignRecords::new(&ir).spanned_definitions("test:design:definition#part"),
            BTreeSet::from(["test:design:definition#part"])
        );
    }
}

#[test]
fn a_multi_definition_scope_spans_file_children_and_their_embedded_children() {
    let mut ir = document();
    ir.design.features[0].component = Some(id("definition", "child"));
    add_child_with_leaf(
        &mut ir,
        Storage::File {
            document: ExternalDocument::document_id("child"),
            source: None,
        },
    );
    assert_eq!(
        *DesignRecords::new(&ir).spanned_definitions("test:design:definition#part"),
        BTreeSet::from([
            "test:design:definition#part",
            "test:design:definition#child",
            "test:design:definition#leaf",
        ])
    );
}

#[test]
fn the_span_of_every_scope_comes_from_one_index() {
    let mut ir = document();
    ir.model.product_definitions[0].storage = Storage::File {
        document: ExternalDocument::document_id("part"),
        source: None,
    };
    ir.model.product_definitions.push(ProductDefinition::new(
        id("definition", "unplaced"),
        Storage::Embedded,
    ));
    let mut other = ir.design.scopes[0].clone();
    other.definition = id("definition", "other");
    other.roots.clear();
    ir.design.scopes.push(other);
    ir.model.product_definitions.push(ProductDefinition::new(
        id("definition", "other"),
        Storage::Embedded,
    ));
    let spans = ir.spanned_definitions_of_scopes();
    assert_eq!(spans.len(), 2);
    for scope in &ir.design.scopes {
        let expected = ir
            .spanned_definitions(&scope.definition)
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();
        assert_eq!(spans[scope.definition.as_str()], expected);
    }
    assert_eq!(
        spans["test:design:definition#part"],
        BTreeSet::from([
            "test:design:definition#part".to_owned(),
            "test:design:definition#unplaced".to_owned(),
        ])
    );
}

#[test]
fn a_scope_leaves_the_bodies_of_its_span_that_it_does_not_place() {
    let mut ir = document();
    add_child_with_leaf(&mut ir, Storage::Embedded);
    let body = ir.model.product_definitions[0].bodies[0].clone();
    let [child, leaf, absent]: [BodyId; 3] = ["child", "leaf", "absent"].map(|key| id("body", key));
    let [.., of_child, of_leaf] = ir.model.product_definitions.as_mut_slice() else {
        panic!("the child and its leaf");
    };
    of_child.bodies = vec![child.clone(), absent.clone()];
    of_leaf.bodies = vec![leaf.clone()];
    for id in [&child, &leaf] {
        let mut record = ir.geometry.bodies[0].clone();
        record.id = id.clone();
        ir.geometry.bodies.push(record);
    }
    ir.design.scopes[0].unproduced = BTreeSet::from([leaf.clone()]);
    assert_eq!(
        ir.unplaced_bodies_of_scopes(),
        [BTreeSet::from([&child, &absent])]
    );
    assert_eq!(
        ir.unproduced_bodies(&ir.design.scopes[0]),
        BTreeSet::from([child, leaf])
    );

    ir.design.scopes[0].current.clear();
    assert!(ir.unplaced_bodies_of_scopes()[0].contains(&body));
}

#[test]
fn a_root_file_does_not_span_a_component_files_embedded_definition_with_same_key() {
    let mut ir = document();
    ir.model.product_definitions[0].id = "test:a:definition#1".try_into().unwrap();
    ir.model.product_definitions[0].storage = Storage::File {
        document: ExternalDocument::document_id("root"),
        source: None,
    };
    ir.design.scopes[0].definition = "test:a:definition#1".try_into().unwrap();
    ir.model.product_definitions.push(ProductDefinition::new(
        "test:b:definition#1".try_into().unwrap(),
        Storage::File {
            document: ExternalDocument::document_id("comp"),
            source: Some(file_source()),
        },
    ));
    ir.model.product_definitions.push(ProductDefinition::new(
        "test:1@b:definition#e".try_into().unwrap(),
        Storage::Embedded,
    ));
    let spanned = DesignRecords::new(&ir).spanned_definitions("test:a:definition#1");
    assert!(
        !spanned.contains("test:1@b:definition#e"),
        "root falsely spanned component embedded definition: {spanned:?}"
    );
}

#[test]
fn spans_marked_and_may_span_visit_each_spanned_definition_once() {
    use crate::ids::{OccurrenceId, ProductDefinitionId};
    use crate::topology::Unstated;

    let build_assembly = |count: usize, mark_last: bool, mark_root: bool| -> CadIr {
        let mut ir = document();
        if mark_root {
            ir.model.product_definitions[0].unstated = Some(Unstated::Members);
        }
        for index in 0..count {
            let def_key = format!("comp{index}");
            let occ_key = format!("occ{index}");
            let def_id: ProductDefinitionId = id("definition", &def_key);
            let occ_id: OccurrenceId = id("occurrence", &occ_key);
            ir.model.product_definitions[0]
                .occurrences
                .push(occ_id.clone());
            ir.model
                .occurrences
                .push(Occurrence::new(occ_id, def_id.clone(), None));
            let mut definition = ProductDefinition::new(def_id, Storage::Embedded);
            if mark_last && index + 1 == count {
                definition.unstated = Some(Unstated::Members);
            }
            ir.model.product_definitions.push(definition);
        }
        ir
    };

    let root = "test:design:definition#part";
    let count = 200;

    let unmarked = build_assembly(count, false, false);
    let records = DesignRecords::new(&unmarked);
    for index in 0..count {
        let component = format!("test:design:definition#comp{index}");
        assert!(!records.spans_marked(root));
        assert!(records.may_span(root, &component));
        assert!(!records.may_span(root, "test:design:definition#absent"));
    }
    assert_eq!(records.marked_definition_visits(), count + 1);
    assert!(!records.spans_marked("test:design:definition#missing"));
    assert_eq!(records.marked_definition_visits(), count + 1);

    let marked_leaf = build_assembly(count, true, false);
    let records = DesignRecords::new(&marked_leaf);
    for _ in 0..count {
        assert!(records.spans_marked(root));
        assert!(records.may_span(root, "test:design:definition#absent"));
    }
    assert!(records.marked_definition_visits() <= count + 1);

    let marked_root = build_assembly(count, false, true);
    let records = DesignRecords::new(&marked_root);
    for _ in 0..count {
        assert!(records.spans_marked(root));
    }
    assert_eq!(records.marked_definition_visits(), 1);
}
