use super::{
    kinds, AnyConstruction, Construction, ConstructionInput, ConstructionKind, ConstructionView,
    InputReference, Kind,
};
use crate::design::ids::{ContainerId, FeatureId};
use crate::design::names::{NameKind, TopoName};
use crate::design::selection::{
    Anchor, DefinitionRef, PickContext, PickTarget, Picked, PrincipalEntity, Selection,
};
use crate::ids::ProductDefinitionId;
use cadmpeg_core::serde_erase::json;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone)]
struct CountedKind;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
struct CountedValue {
    value: u32,
    #[serde(skip)]
    clones: Rc<Cell<usize>>,
}

impl Clone for CountedValue {
    fn clone(&self) -> Self {
        self.clones.set(self.clones.get() + 1);
        Self {
            value: self.value,
            clones: Rc::clone(&self.clones),
        }
    }
}

impl super::sealed::Sealed for CountedKind {}
impl ConstructionKind for CountedKind {
    type Value = CountedValue;

    const KIND: Kind = Kind::Point;

    fn view(_: &Construction<Self>) -> ConstructionView<'_> {
        panic!("the test only serializes a construction of this kind")
    }
}

#[test]
fn an_input_picks_a_principal_element_in_every_state_but_not_of_another_definition() {
    let plane = |container| {
        Picked::new(PickTarget::Principal {
            entity: PrincipalEntity::XzPlane,
            container,
        })
    };
    let input = |at, picks| ConstructionInput::coincident(Selection::named(at, picks).unwrap());
    let container = ContainerId::mint("test:model:container#1").unwrap();

    for at in [Anchor::Input, Anchor::Current] {
        assert_eq!(
            input(at.clone(), vec![plane(None)]).principal(),
            Some((PrincipalEntity::XzPlane, None))
        );
        assert_eq!(
            input(at, vec![plane(Some(container.clone()))]).principal(),
            Some((PrincipalEntity::XzPlane, Some(&container)))
        );
    }

    let mut elsewhere = plane(None);
    elsewhere.context = Some(PickContext::Definition(DefinitionRef::new(
        ProductDefinitionId::mint("test:model:product-definition#other").unwrap(),
    )));
    assert_eq!(input(Anchor::Input, vec![elsewhere]).principal(), None);
    assert_eq!(
        input(Anchor::Input, vec![plane(None), plane(Some(container))]).principal(),
        None
    );
}

#[test]
fn each_input_of_a_construction_has_a_link_name() {
    let feature = FeatureId::mint("test:design:feature#block").unwrap();
    let edge = PickTarget::Entity(TopoName::Generated {
        kind: NameKind::Edge,
        feature: feature.clone(),
        role: None,
        generator: None,
        index: None,
    });
    let datum = PickTarget::Datum {
        feature: feature.clone(),
        part: None,
    };
    let pick =
        |target| ConstructionInput::coincident(Selection::one(Anchor::Input, Picked::new(target)));
    let nested = Construction::<kinds::Plane>::new(vec![pick(datum)], None);
    let axis = Construction::<kinds::Axis>::new(
        vec![
            pick(edge),
            ConstructionInput {
                reference: Some(InputReference::Built(Box::new(AnyConstruction::Plane(
                    nested,
                )))),
                ..ConstructionInput::new()
            },
            ConstructionInput::new(),
        ],
        None,
    );
    let names = axis.link_names();
    assert_eq!(names.len(), 3);
    assert!(names[..2]
        .iter()
        .all(|name| name.contains(feature.as_str())));
    assert!(Construction::<kinds::Axis>::default()
        .link_names()
        .is_empty());
}

#[test]
fn construction_serialization_borrows_its_resolved_value() {
    let clones = Rc::new(Cell::new(0));
    let construction = Construction::<CountedKind> {
        resolved: Some(CountedValue {
            value: 7,
            clones: Rc::clone(&clones),
        }),
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: std::collections::BTreeMap::new(),
    };
    let wire = json::to_value(&construction).expect("serialize resolved construction");
    assert_eq!(clones.get(), 0);
    assert_eq!(
        wire,
        cadmpeg_core::json!({"inputs":[],"after":[],"resolved":7,"resolved_in":{}})
    );
}
