// SPDX-License-Identifier: Apache-2.0
//! The one in-place walk over every record of a document.
//!
//! `#[derive(Nodes)]` and the record macros of `identity_rewrite` list the
//! fields of each record once, and destructure it without a rest pattern, so
//! a walk reaches every field. A [`Visit`] takes what it needs from the walk:
//! the numbers, the identities, or a record of one type.

use std::collections::{BTreeMap, BTreeSet};

/// What a walk takes. Each method takes nothing unless the visitor states it.
pub(crate) trait Visit: Sized {
    /// Whether the walk visits the keys of maps and the members of sets, and
    /// so takes each apart and builds it again.
    const KEYS: bool;

    fn f32(&mut self, _: &mut f32) {}

    fn f64(&mut self, _: &mut f64) {}

    /// The text of a typed identity.
    fn id(&mut self, _: &str) {}

    /// A record, before its fields. `false` where the visitor walked them or
    /// leaves them out.
    fn node<T: Nodes>(&mut self, _: &mut T) -> bool {
        true
    }

    /// An instance target, by its parts. `false` as for [`Visit::node`].
    fn target<E: Nodes, S: Nodes>(&mut self, _: &mut E, _: &mut Option<S>) -> bool {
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
}

/// A value of a document.
pub(crate) trait Nodes: 'static {
    /// Walks what the value holds.
    fn fields<V: Visit>(&mut self, visit: &mut V);

    /// Shows the value to `visit`, then walks what it holds.
    fn nodes<V: Visit>(&mut self, visit: &mut V) {
        self.fields(visit);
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
    String,
    (),
    std::num::NonZeroU32,
    std::num::NonZeroU64,
    std::num::NonZeroUsize,
    std::num::NonZeroI8,
    std::num::NonZeroI64,
    cadmpeg_core::decode::ArenaClass,
    cadmpeg_core::text::CodecId,
    cadmpeg_core::text::NonBlankString,
);

impl Nodes for f32 {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        visit.f32(self);
    }
}

impl Nodes for f64 {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        visit.f64(self);
    }
}

impl Nodes for crate::math::Point2 {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        let Self { u, v } = self;
        u.nodes(visit);
        v.nodes(visit);
    }
}

macro_rules! spatial {
    ($($ty:ty),* $(,)?) => {
        $(
            impl Nodes for $ty {
                fn fields<V: Visit>(&mut self, visit: &mut V) {
                    let Self { x, y, z } = self;
                    x.nodes(visit);
                    y.nodes(visit);
                    z.nodes(visit);
                }
            }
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
}

macro_rules! tuples {
    ($($type:ident : $index:tt),+ $(,)?) => {
        impl<$($type: Nodes),+> Nodes for ($($type,)+) {
            fn fields<V: Visit>(&mut self, visit: &mut V) {
                $(self.$index.nodes(visit);)+
            }
        }
    };
}

tuples!(A: 0, B: 1);
tuples!(A: 0, B: 1, C: 2);
tuples!(A: 0, B: 1, C: 2, D: 3);

impl<T: Nodes> Nodes for Option<T> {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        if let Some(value) = self {
            value.nodes(visit);
        }
    }
}

impl<T: Nodes> Nodes for Vec<T> {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        for value in self {
            value.nodes(visit);
        }
    }
}

impl<T: Nodes> Nodes for [T] {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        for value in self {
            value.nodes(visit);
        }
    }
}

impl<T: Nodes, const N: usize> Nodes for [T; N] {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        for value in self {
            value.nodes(visit);
        }
    }
}

impl<T: Nodes + ?Sized> Nodes for Box<T> {
    fn fields<V: Visit>(&mut self, visit: &mut V) {
        (**self).nodes(visit);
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
