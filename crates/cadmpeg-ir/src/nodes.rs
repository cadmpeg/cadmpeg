// SPDX-License-Identifier: Apache-2.0
//! The one in-place walk over every record of a document.
//!
//! `#[derive(Nodes)]` and the record macros of `identity_rewrite` list the
//! fields of each record once, and destructure it without a rest pattern, so
//! a walk reaches every field. A [`Visit`] takes what it needs from the walk:
//! the numbers, the identities, or a record of one type.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Display, Write as _};

use serde::Serialize;
use serde_json::Value;

use crate::ids::{Identity, IdentityError};

/// What a changing walk takes. Each method takes nothing unless the visitor
/// states it.
pub(crate) trait Visit: Sized {
    /// Whether the walk visits the keys of maps and the members of sets, and
    /// so takes each apart and builds it again.
    const KEYS: bool;

    fn f32(&mut self, _: &mut f32) {}

    fn f64(&mut self, _: &mut f64) {}

    /// The text of a typed identity.
    fn id(&mut self, _: &str) {}

    /// A typed identity that the visitor can replace.
    fn identity(&mut self, identity: &mut Identity) {
        self.id(identity.as_str());
    }

    /// A record, before its fields. `false` where the visitor walked them or
    /// leaves them out.
    fn node<T: Nodes>(&mut self, _: &mut T) -> bool {
        true
    }

    /// An instance target, by its parts. `false` as for [`Visit::node`].
    fn target<E: Entity, P: Nodes, S: Nodes>(
        &mut self,
        _: &mut E,
        _: &mut Option<P>,
        _: &mut Option<S>,
    ) -> bool {
        true
    }

    /// A process choice, by its cached value and the parameters that the
    /// value is read from.
    fn choice<T: Nodes, P: Nodes + Ord>(&mut self, _: &mut Option<T>, _: &mut BTreeSet<P>) {}

    /// A construction, by its cached values. `cached` where inputs or steps
    /// give the value.
    fn construction<K: Nodes + Ord + Clone, T: Nodes>(
        &mut self,
        _cached: bool,
        _: &mut Option<T>,
        _: &mut BTreeMap<K, T>,
    ) {
    }

    /// The hooks of [`Look`] that a walk written once for both forms calls.
    fn workpiece(&mut self, _: Option<u32>, _selection: bool) {}
    fn dimension(&mut self, _: &'static str, _: &'static str, _: &dyn Fn() -> Option<Value>) {}
    fn enter(&mut self, _: &dyn Display) {}
    fn leave(&mut self) {}
    fn mark(&self) -> Vec<String> {
        Vec::new()
    }
    fn resume(&mut self, _: Vec<String>) {}
}

/// What a reading walk takes: the hooks of [`Visit`] over a borrowed value,
/// and the way from the record to each value.
#[expect(
    clippy::ref_option,
    reason = "one walk body calls this trait and `Visit` with the same fields"
)]
pub(crate) trait Look: Sized {
    fn id(&mut self, _: &str) {}

    fn identity(&mut self, identity: &Identity) {
        self.id(identity.as_str());
    }

    fn node<T: Nodes>(&mut self, _: &T) -> bool {
        true
    }

    fn target<E: Entity, P: Nodes, S: Nodes>(
        &mut self,
        _: &E,
        _: &Option<P>,
        _: &Option<S>,
    ) -> bool {
        true
    }

    fn choice<T: Nodes, P: Nodes + Ord>(&mut self, _: &Option<T>, _: &BTreeSet<P>) {}

    fn construction<K: Nodes + Ord + Clone, T: Nodes>(
        &mut self,
        _cached: bool,
        _: &Option<T>,
        _: &BTreeMap<K, T>,
    ) {
    }

    /// The workpiece that a process record reads its picks on. `selection`
    /// where the picks are a selection of the workpiece's entities.
    fn workpiece(&mut self, _: Option<u32>, _selection: bool) {}

    /// A dimension: what its literal measures, the arm, and the arm's value.
    fn dimension(&mut self, _: &'static str, _: &'static str, _: &dyn Fn() -> Option<Value>) {}

    /// A field, variant, index, or map key on the way to the next value.
    fn enter(&mut self, _: &dyn Display) {}

    fn leave(&mut self) {}

    /// The way to the value at hand, for a walk that takes it up again.
    fn mark(&self) -> Vec<String> {
        Vec::new()
    }

    fn resume(&mut self, _: Vec<String>) {}
}

/// A value of a document.
pub(crate) trait Nodes: 'static {
    /// Walks what the value holds, to change it.
    fn fields<V: Visit>(&mut self, visit: &mut V);

    /// Walks what the value holds, to read it.
    fn look_fields<L: Look>(&self, look: &mut L);

    /// Shows the value to `visit`, then walks what it holds.
    fn nodes<V: Visit>(&mut self, visit: &mut V) {
        self.fields(visit);
    }

    /// Shows the value to `look`, then walks what it holds.
    fn look<L: Look>(&self, look: &mut L) {
        self.look_fields(look);
    }

    /// The text of the value as a map key.
    fn key(&self) -> Option<&str> {
        None
    }
}

struct Ids<'a>(&'a mut BTreeSet<String>);

impl Look for Ids<'_> {
    fn id(&mut self, id: &str) {
        self.0.insert(id.to_owned());
    }
}

/// Adds to `ids` each typed identity that `record` holds, as a value or as a
/// map key.
pub(crate) fn add_ids<T: Nodes + ?Sized>(record: &T, ids: &mut BTreeSet<String>) {
    record.look(&mut Ids(ids));
}

struct Rename<'a> {
    new: &'a dyn Fn(&str) -> Option<String>,
    result: Result<(), IdentityError>,
}

impl Visit for Rename<'_> {
    const KEYS: bool = true;

    fn identity(&mut self, identity: &mut Identity) {
        let Some(new) = (self.new)(identity.as_str()) else {
            return;
        };
        match Identity::new(new) {
            Ok(new) => *identity = new,
            Err(error) => self.result = Err(error),
        }
    }
}

/// Replaces each typed identity that `record` holds and `new` gives another
/// for.
pub(crate) fn rename_identities<T: Nodes + ?Sized>(
    record: &mut T,
    new: &dyn Fn(&str) -> Option<String>,
) -> Result<(), IdentityError> {
    let mut rename = Rename {
        new,
        result: Ok(()),
    };
    record.nodes(&mut rename);
    rename.result
}

/// A variant's name in `snake_case`, as serde writes it in a path.
pub(crate) struct Snake(pub(crate) &'static str);

impl Display for Snake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (at, letter) in self.0.char_indices() {
            if at > 0 && letter.is_ascii_uppercase() {
                f.write_char('_')?;
            }
            f.write_char(letter.to_ascii_lowercase())?;
        }
        Ok(())
    }
}

/// What a reading walk of the model arenas does with each record.
pub(crate) trait RecordLook {
    fn record<T: Nodes>(&mut self, id: &str, record: &T);
}

/// An entity that an instance target names.
pub(crate) trait Entity: Nodes + Clone + Serialize {
    /// The arena and the id of the topology or geometry record that the value
    /// names.
    fn topology(&self) -> Option<(&str, &str)>;
}

/// The step of a walk that is written once: `&mut T` changes, `&T` reads.
pub(crate) trait Go<V> {
    fn go(self, visit: &mut V);
}

impl<T: Nodes + ?Sized, V: Visit> Go<V> for &mut T {
    fn go(self, visit: &mut V) {
        self.nodes(visit);
    }
}

impl<T: Nodes + ?Sized, L: Look> Go<L> for &T {
    fn go(self, look: &mut L) {
        self.look(look);
    }
}

struct Zero;

impl Visit for Zero {
    const KEYS: bool = false;

    fn f32(&mut self, value: &mut f32) {
        if *value == 0.0 {
            *value = 0.0;
        }
    }

    fn f64(&mut self, value: &mut f64) {
        if *value == 0.0 {
            *value = 0.0;
        }
    }
}

/// In-place normalization of floating-point zero.
pub(crate) trait OneZero {
    fn one_zero(&mut self);
}

impl<T: Nodes + ?Sized> OneZero for T {
    fn one_zero(&mut self) {
        self.nodes(&mut Zero);
    }
}

macro_rules! leaves {
    ($($ty:ty),* $(,)?) => {
        $(
            impl Nodes for $ty {
                fn fields<V: Visit>(&mut self, _: &mut V) {}
                fn look_fields<L: Look>(&self, _: &mut L) {}
            }
        )*
    };
}

leaves!(
    bool,
    char,
    u8,
    u16,
    u32,
    u64,
    usize,
    i8,
    i16,
    i32,
    i64,
    isize,
    (),
    std::num::NonZeroU32,
    std::num::NonZeroU64,
    std::num::NonZeroUsize,
    std::num::NonZeroI8,
    std::num::NonZeroI64,
    cadmpeg_core::decode::ArenaClass,
    cadmpeg_core::text::CodecId,
);

impl Nodes for String {
    fn fields<V: Visit>(&mut self, _: &mut V) {}
    fn look_fields<L: Look>(&self, _: &mut L) {}
    fn key(&self) -> Option<&str> {
        Some(self)
    }
}

impl Nodes for cadmpeg_core::text::NonBlankString {
    fn fields<V: Visit>(&mut self, _: &mut V) {}
    fn look_fields<L: Look>(&self, _: &mut L) {}
    fn key(&self) -> Option<&str> {
        Some(self.as_str())
    }
}

impl Nodes for f32 {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        visit.f32(self);
    }
    fn look_fields<L: Look>(&self, _: &mut L) {}
}

impl Nodes for f64 {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        visit.f64(self);
    }
    fn look_fields<L: Look>(&self, _: &mut L) {}
}

walks!([] crate::math::Point2, this, visit => {
    let Self { u, v } = this;
    step!(visit, "u", u);
    step!(visit, "v", v);
});

macro_rules! spatial {
    ($($ty:ty),* $(,)?) => {
        $(
            walks!([] $ty, this, visit => {
                let Self { x, y, z } = this;
                step!(visit, "x", x);
                step!(visit, "y", y);
                step!(visit, "z", z);
            });
        )*
    };
}

spatial!(crate::math::Point3, crate::math::Vector3);

impl<K: Nodes + Ord, V: Nodes> Nodes for BTreeMap<K, V> {
    fn fields<W: Visit>(&mut self, visit: &mut W) {
        if W::KEYS {
            *self = std::mem::take(self)
                .into_iter()
                .map(|(mut key, mut value)| {
                    key.nodes(visit);
                    value.nodes(visit);
                    (key, value)
                })
                .collect();
        } else {
            for value in self.values_mut() {
                value.nodes(visit);
            }
        }
    }

    fn look_fields<L: Look>(&self, look: &mut L) {
        for (index, (key, value)) in self.iter().enumerate() {
            match key.key() {
                Some(text) => look.enter(&text),
                None => look.enter(&index),
            }
            key.look(look);
            value.look(look);
            look.leave();
        }
    }
}

impl<T: Nodes + Ord> Nodes for BTreeSet<T> {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        if V::KEYS {
            *self = std::mem::take(self)
                .into_iter()
                .map(|mut member| {
                    member.nodes(visit);
                    member
                })
                .collect();
        }
    }

    fn look_fields<L: Look>(&self, look: &mut L) {
        for (index, member) in self.iter().enumerate() {
            step!(look, index, member);
        }
    }
}

macro_rules! tuples {
    ($($type:ident : $index:tt),+ $(,)?) => {
        impl<$($type: Nodes),+> Nodes for ($($type,)+) {
            fn fields<V: Visit>(&mut self, visit: &mut V) {
                $(self.$index.nodes(visit);)+
            }

            fn look_fields<L: Look>(&self, look: &mut L) {
                $(step!(look, $index, &self.$index);)+
            }
        }
    };
}

tuples!(A: 0, B: 1);
tuples!(A: 0, B: 1, C: 2);
tuples!(A: 0, B: 1, C: 2, D: 3);

walks!([T: Nodes] Option<T>, this, visit => {
    if let Some(value) = this {
        value.go(visit);
    }
});

macro_rules! list {
    ([$($generics:tt)*] $ty:ty) => {
        walks!([$($generics)*] $ty, this, visit => {
            for (index, value) in this.into_iter().enumerate() {
                step!(visit, index, value);
            }
        });
    };
}

list!([T: Nodes] Vec<T>);
list!([T: Nodes, const N: usize] [T; N]);

impl<T: Nodes> Nodes for [T] {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        for value in self {
            value.nodes(visit);
        }
    }

    fn look_fields<L: Look>(&self, look: &mut L) {
        for (index, value) in self.iter().enumerate() {
            step!(look, index, value);
        }
    }
}

impl<T: Nodes + ?Sized> Nodes for Box<T> {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        (**self).nodes(visit);
    }

    fn look_fields<L: Look>(&self, look: &mut L) {
        (**self).look(look);
    }
}

#[cfg(test)]
mod tests {
    use super::OneZero;

    #[test]
    fn derived_walk_includes_fields_skipped_by_serde() {
        #[derive(serde::Serialize, cadmpeg_derive::Nodes)]
        struct Fixture {
            #[serde(skip)]
            hidden: f64,
            values: [f32; 2],
        }

        let mut fixture = Fixture {
            hidden: -0.0,
            values: [-0.0, 1.0],
        };
        fixture.one_zero();
        assert_eq!(fixture.hidden.to_bits(), 0);
        assert_eq!(fixture.values.map(f32::to_bits), [0, 1.0_f32.to_bits()]);
    }

    #[test]
    fn deeply_nested_options_and_picks_are_walked_without_recursion() {
        use crate::design::dimension::Dimension;
        use crate::design::options::NativeOption;
        use crate::design::selection::{PickDomain, PickTarget, Picked};
        use crate::scalar::FiniteReal;

        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                let mut option =
                    NativeOption::Real(Dimension::Literal(FiniteReal::new(-0.0).unwrap()));
                for _ in 0..1000 {
                    option = NativeOption::List(vec![option]);
                }
                option.one_zero();
                for _ in 0..1000 {
                    let NativeOption::List(mut children) = option else {
                        panic!("list")
                    };
                    option = children.pop().unwrap();
                }
                let NativeOption::Real(Dimension::Literal(value)) = option else {
                    panic!("real")
                };
                assert_eq!(value.get().to_bits(), 0);

                let make_pick = |domain| Picked {
                    domain: Some(domain),
                    ..Picked::new(PickTarget::Component)
                };
                let mut pick = make_pick(PickDomain::EdgeInterval {
                    start: FiniteReal::new(-0.0).unwrap(),
                    end: FiniteReal::new(1.0).unwrap(),
                });
                for _ in 0..1000 {
                    pick = make_pick(PickDomain::Limits {
                        start: Some(Box::new(pick)),
                        end: None,
                    });
                }
                pick.one_zero();
                for _ in 0..1000 {
                    let Some(PickDomain::Limits {
                        start: Some(child),
                        end: None,
                    }) = pick.domain
                    else {
                        panic!("limits")
                    };
                    pick = *child;
                }
                let Some(PickDomain::EdgeInterval { start, end }) = pick.domain else {
                    panic!("interval")
                };
                assert_eq!(start.get().to_bits(), 0);
                assert_eq!(end.get(), 1.0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn deeply_nested_constructions_are_walked_without_recursion() {
        use crate::design::construction::{
            kinds, AnyConstruction, Construction, ConstructionInput, InputReference,
        };
        use crate::math::Point3;
        use crate::scalar::FinitePoint3;
        use std::collections::BTreeMap;

        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                let make = |reference: Option<InputReference>, resolved: Option<FinitePoint3>| {
                    Construction::<kinds::Point> {
                        inputs: reference
                            .into_iter()
                            .map(|reference| ConstructionInput {
                                reference: Some(reference),
                                ..ConstructionInput::new()
                            })
                            .collect(),
                        after: Vec::new(),
                        solution: None,
                        mode: None,
                        resolved,
                        resolved_in: BTreeMap::new(),
                    }
                };
                let origin = FinitePoint3::new(Point3::new(-0.0, 1.0, -0.0)).unwrap();
                let mut value = AnyConstruction::Point(make(None::<InputReference>, Some(origin)));
                for _ in 0..1000 {
                    value = AnyConstruction::Point(make(
                        Some(InputReference::Built(Box::new(value))),
                        None,
                    ));
                }
                value.one_zero();
                for _ in 0..1000 {
                    let AnyConstruction::Point(mut construction) = value else {
                        panic!("point")
                    };
                    let Some(InputReference::Built(child)) =
                        construction.inputs.pop().unwrap().reference
                    else {
                        panic!("nested")
                    };
                    value = *child;
                }
                let AnyConstruction::Point(construction) = value else {
                    panic!("point")
                };
                let point = construction.resolved.unwrap();
                assert_eq!(point.x.to_bits(), 0);
                assert_eq!(point.y, 1.0);
                assert_eq!(point.z.to_bits(), 0);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn normalizes_nested_zero_without_changing_other_values() {
        let nan = f64::from_bits(0x7ff8_0000_0000_0001);
        let mut values = vec![Some([-0.0, 0.0, -2.0, nan]), None];
        values.one_zero();
        let [negative, positive, other, preserved_nan] = values[0].unwrap();
        assert_eq!(negative.to_bits(), 0.0_f64.to_bits());
        assert_eq!(positive.to_bits(), 0.0_f64.to_bits());
        assert_eq!(other.to_bits(), (-2.0_f64).to_bits());
        assert_eq!(preserved_nan.to_bits(), nan.to_bits());
        assert_eq!(values[1], None);

        let mut binary32 = -0.0_f32;
        binary32.one_zero();
        assert_eq!(binary32.to_bits(), 0.0_f32.to_bits());
    }
}
