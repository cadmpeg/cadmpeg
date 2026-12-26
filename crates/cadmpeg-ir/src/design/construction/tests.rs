use super::{Construction, ConstructionInput, ConstructionKind, ConstructionView, Kind};
use crate::design::ids::ContainerId;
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
    let plane = |container| Picked {
        target: PickTarget::Principal {
            entity: PrincipalEntity::XzPlane,
            container,
        },
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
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
    elsewhere.context = Some(PickContext::Definition(DefinitionRef {
        definition: ProductDefinitionId::mint("test:model:product-definition#other").unwrap(),
        configuration: None,
    }));
    assert_eq!(input(Anchor::Input, vec![elsewhere]).principal(), None);
    assert_eq!(
        input(Anchor::Input, vec![plane(None), plane(Some(container))]).principal(),
        None
    );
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
