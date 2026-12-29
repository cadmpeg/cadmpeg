// SPDX-License-Identifier: Apache-2.0

use super::{walk, At};
use cadmpeg_ir::design::dimension::ParamRef;
use cadmpeg_ir::test_support::process::document;

#[test]
fn the_walk_finds_the_values_a_record_holds() {
    let ir = document();
    let mill = &ir.process.operations[2];
    let found = walk(mill).unwrap();
    let at: Vec<String> = found
        .choices
        .iter()
        .map(|choice| choice.at.to_string())
        .collect();
    assert_eq!(at, ["/heights/bottom/from"]);
    assert!(matches!(
        found.references.as_slice(),
        [(at, ParamRef::Process(id))]
            if at.to_string() == "/heights/bottom/offset/value"
                && id.as_str() == "test:process:parameter#depth"
    ));
    assert_eq!(
        found.workpieces,
        [(
            At(vec![
                "geometry".to_owned(),
                "0".to_owned(),
                "source".to_owned(),
                "value".to_owned(),
                "0".to_owned(),
            ]),
            Some(0)
        )]
    );
    assert_eq!(found.anchors.len(), 1);
}

#[test]
fn enclosing_does_not_match_map_key_containing_slash() {
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::names::TopoName;
    use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Picks, SetSelection};
    use serde::Serialize;
    use std::collections::BTreeMap;
    #[derive(Serialize)]
    enum Entry {
        Sel(SetSelection),
        Wrap { pick: Box<Picked> },
    }
    let mut map = BTreeMap::new();
    let sel = SetSelection::new(Anchor::Current, Picks::Unread);
    let pick = Picked::new(PickTarget::Entity(TopoName::Generated {
        kind: cadmpeg_ir::design::names::NameKind::Face,
        feature: FeatureId::try_from("test:design:feature#extrude".to_owned()).unwrap(),
        role: None,
        generator: None,
        index: Some(0),
    }));
    map.insert("a".to_owned(), Entry::Sel(sel));
    map.insert(
        "a/b".to_owned(),
        Entry::Wrap {
            pick: Box::new(pick),
        },
    );
    let found = walk(&map).unwrap();
    assert_eq!(found.anchors.len(), 1);
    assert_eq!(found.picks.len(), 1);
    assert!(
        found.anchored_picks().next().is_none(),
        "sibling map key 'a/b' falsely matched ancestor 'a'"
    );
}

#[test]
fn walk_reports_serialization_error_instead_of_truncating() {
    use serde::ser::{SerializeStruct, Serializer};
    struct FailingRecord;
    impl serde::Serialize for FailingRecord {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut s = serializer.serialize_struct("Choice", 1)?;
            s.serialize_field("value", &1)?;
            s.end()?;
            Err(serde::ser::Error::custom("boom"))
        }
    }
    assert!(matches!(
        walk(&FailingRecord),
        Err(cadmpeg_ir::hash::finite_json::CanonicalJsonError::Serialize(_))
    ));
}
