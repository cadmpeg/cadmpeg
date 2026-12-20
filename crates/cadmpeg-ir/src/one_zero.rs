// SPDX-License-Identifier: Apache-2.0
//! In-place normalization of floating-point zero.

pub(crate) trait OneZero {
    fn one_zero(&mut self);
}

macro_rules! zero_free {
    ($($ty:ty),* $(,)?) => {
        $(
            impl OneZero for $ty {
                fn one_zero(&mut self) {}
            }
        )*
    };
}

zero_free!(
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
    cadmpeg_core::text::CodecId,
    cadmpeg_core::text::NonBlankString,
    crate::ids::Identity,
    crate::ids::IdentityKey,
    crate::ids::NativeId,
);

macro_rules! floats {
    ($($float:ty),* $(,)?) => {
        $(
            impl OneZero for $float {
                fn one_zero(&mut self) {
                    if *self == 0.0 {
                        *self = 0.0;
                    }
                }
            }
        )*
    };
}

floats!(f32, f64);

impl OneZero for crate::math::Point2 {
    fn one_zero(&mut self) {
        self.u.one_zero();
        self.v.one_zero();
    }
}

macro_rules! spatial {
    ($($ty:ty),* $(,)?) => {
        $(
            impl OneZero for $ty {
                fn one_zero(&mut self) {
                    self.x.one_zero();
                    self.y.one_zero();
                    self.z.one_zero();
                }
            }
        )*
    };
}

spatial!(crate::math::Point3, crate::math::Vector3);

impl<K: Ord, V: OneZero> OneZero for std::collections::BTreeMap<K, V> {
    fn one_zero(&mut self) {
        for value in self.values_mut() {
            value.one_zero();
        }
    }
}

impl<T: Ord> OneZero for std::collections::BTreeSet<T> {
    fn one_zero(&mut self) {}
}

macro_rules! tuples {
    ($($type:ident : $index:tt),+ $(,)?) => {
        impl<$($type: OneZero),+> OneZero for ($($type,)+) {
            fn one_zero(&mut self) {
                $(self.$index.one_zero();)+
            }
        }
    };
}

tuples!(A: 0, B: 1);
tuples!(A: 0, B: 1, C: 2);
tuples!(A: 0, B: 1, C: 2, D: 3);

impl<T: OneZero> OneZero for Option<T> {
    fn one_zero(&mut self) {
        if let Some(value) = self {
            value.one_zero();
        }
    }
}

impl<T: OneZero> OneZero for Vec<T> {
    fn one_zero(&mut self) {
        for value in self {
            value.one_zero();
        }
    }
}

impl<T: OneZero> OneZero for [T] {
    fn one_zero(&mut self) {
        for value in self {
            value.one_zero();
        }
    }
}

impl<T: OneZero, const N: usize> OneZero for [T; N] {
    fn one_zero(&mut self) {
        for value in self {
            value.one_zero();
        }
    }
}

impl<T: OneZero + ?Sized> OneZero for Box<T> {
    fn one_zero(&mut self) {
        (**self).one_zero();
    }
}

/// Normalizes floating-point `-0.0` across `ir` in parallel across arenas and chunks.
pub(crate) fn one_zero_ir(ir: &mut crate::CadIr) {
    let workers = cadmpeg_core::parallelism();
    if workers <= 1 {
        ir.one_zero();
        return;
    }
    ir.tolerances.one_zero();
    ir.design.names.one_zero();

    let mut tasks: Vec<Box<dyn FnOnce() + Send + '_>> = Vec::new();
    macro_rules! push_arenas {
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
            $(
                let chunk_size = if matches!(stringify!($field), "evaluations" | "states") {
                    2
                } else {
                    512
                };
                if ir.$home.$field.len() < chunk_size {
                    ir.$home.$field.one_zero();
                } else {
                    for chunk in ir.$home.$field.chunks_mut(chunk_size) {
                        tasks.push(Box::new(move || chunk.one_zero()));
                    }
                }
            )*
        };
    }
    crate::document::every_arena_registry!(push_arenas);
    if tasks.len() <= 1 {
        for task in tasks {
            task();
        }
        return;
    }
    let helpers = workers.min(tasks.len()) - 1;
    let queue = std::sync::Mutex::new(tasks.into_iter());
    let worker = || loop {
        let next = queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .next();
        let Some(task) = next else {
            break;
        };
        task();
    };
    cadmpeg_core::parallelism::join_pool(helpers, &worker, worker);
}

#[cfg(test)]
mod tests {
    use super::OneZero;

    #[test]
    fn derived_walk_includes_fields_skipped_by_serde() {
        #[derive(serde::Serialize, cadmpeg_derive::OneZero)]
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
                    target: PickTarget::Component,
                    context: None,
                    native: None,
                    domain: Some(domain),
                    witness: None,
                    resolved: None,
                    resolution: None,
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
        use crate::units::FinitePoint3;
        use std::collections::BTreeMap;

        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                let make = |reference: Option<InputReference>, resolved: Option<FinitePoint3>| {
                    Construction::<kinds::Point> {
                        inputs: reference
                            .into_iter()
                            .map(|reference| ConstructionInput {
                                role: None,
                                reference: Some(reference),
                                value: None,
                                reversed: None,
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
