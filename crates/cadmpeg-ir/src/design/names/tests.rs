// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::*;

fn feature(name: &str) -> FeatureId {
    FeatureId::mint(format!("test:design:feature#{name}")).unwrap()
}

fn generated(name: &str, kind: NameKind, generator: Option<TopoName>) -> TopoName {
    TopoName::Generated {
        kind,
        feature: feature(name),
        role: None,
        generator: generator.map(|of| Generator::Entity(Box::new(of))),
        index: None,
    }
}

fn merged(from: impl IntoIterator<Item = TopoName>) -> TopoName {
    TopoName::Merged {
        feature: None,
        from: from.into_iter().collect(),
    }
}

#[test]
fn a_name_gives_each_nested_name_and_feature_from_the_outside_in() {
    let face = |name| generated(name, NameKind::Face, None);
    let swept = generated(
        "sweep",
        NameKind::Face,
        Some(TopoName::Bounded {
            faces: [face("a"), face("b")].into(),
            ends: [face("c")].into(),
            index: None,
        }),
    );
    let name = TopoName::Split {
        feature: None,
        from: Box::new(TopoName::Modified {
            feature: feature("draft"),
            from: Box::new(swept),
        }),
        piece: None,
        side: None,
    };
    assert_eq!(name.nested().count(), 7);
    assert_eq!(name.nested().next(), Some(&name));
    assert_eq!(name.feature(), None);
    assert_eq!(
        name.features().cloned().collect::<Vec<_>>(),
        ["draft", "sweep", "a", "b", "c"].map(feature)
    );
}

#[test]
fn a_merged_name_derives_one_kind_only_where_its_members_agree() {
    let face = generated("a", NameKind::Face, None);
    let blend = TopoName::Blend {
        feature: feature("round"),
        between: vec![generated("b", NameKind::Edge, None)],
        index: None,
    };
    let edge = generated("a", NameKind::Edge, None);
    let faces = merged([face.clone(), blend]);
    assert_eq!(faces.kind(), Some(NameKind::Face));
    let mixed = merged([faces, edge]);
    assert_eq!(mixed.kind(), None);
    assert_eq!(mixed.kinds(), [NameKind::Face, NameKind::Edge].into());
    assert_eq!(merged([]).kind(), None);
}

#[test]
fn a_body_is_named_only_where_one_feature_claims_it() {
    let body = |name: &str| BodyId::mint(format!("test:brep:body#{name}")).unwrap();
    let mut names = NameTable::default();

    let named = names.name_produced_bodies([
        (body("one"), feature("a")),
        (body("one"), feature("a")),
        (body("two"), feature("a")),
        (body("two"), feature("b")),
    ]);
    assert_eq!(named, [body("one")]);
    assert!(names
        .name_produced_bodies([(body("one"), feature("b"))])
        .is_empty());
    let entries = names.into_entries();
    assert_eq!(
        entries[&EntityRef::Body(body("one"))].name,
        Some(TopoName::made_body(feature("a"), None))
    );
    assert!(!entries.contains_key(&EntityRef::Body(body("two"))));
}

#[test]
fn an_edge_takes_two_different_faces_and_a_vertex_the_stated_number() {
    let face = |name: &str| generated(name, NameKind::Face, None);
    assert!(TopoName::between([face("a"), face("a")], BTreeSet::new()).is_none());
    assert!(TopoName::between([face("a"), face("b")], BTreeSet::new()).is_some());
    let faces = || [face("a"), face("b"), face("b")];
    assert!(TopoName::meeting(faces(), 3).is_none());
    assert!(TopoName::meeting(faces(), 2).is_some());
}
