// SPDX-License-Identifier: Apache-2.0
//! Name intervals of reconstructed payloads and the named points in them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use super::payload_name::FeaturePayloadName;
use super::{parse_sketch_point_name, FeatureConstructionPayload, FeaturePayloadScalar};
use cadmpeg_ir::scalar::FiniteVector;

pub(super) struct NameInterval<'a> {
    pub(super) name: &'a FeaturePayloadName,
    pub(super) end: u64,
}

impl NameInterval<'_> {
    pub(super) fn members<'a, T>(
        &self,
        records: &'a [T],
        payload: impl Fn(&T) -> &str,
        offset: impl Fn(&T) -> u64,
    ) -> Vec<&'a T> {
        let mut members = records
            .iter()
            .filter(|record| {
                payload(record) == self.name.construction_payload
                    && offset(record) > self.name.frame.offset()
                    && offset(record) < self.end
            })
            .collect::<Vec<_>>();
        members.sort_by_key(|record| offset(record));
        members
    }
}

pub(super) fn name_intervals<'a>(
    payload: &FeatureConstructionPayload,
    names: &'a [FeaturePayloadName],
) -> impl Iterator<Item = NameInterval<'a>> {
    let mut names = names
        .iter()
        .filter(|name| name.construction_payload == payload.id)
        .collect::<Vec<_>>();
    names.sort_by_key(|name| name.frame.offset());
    let end = payload.content.byte_len();
    (0..names.len()).map(move |ordinal| NameInterval {
        name: names[ordinal],
        end: ordinal
            .checked_add(1)
            .and_then(|next| names.get(next))
            .map_or(end, |next| next.frame.offset()),
    })
}

pub(super) struct NamedPoint<'a> {
    pub(super) name: &'a str,
    pub(super) scalar_fields: [String; 2],
    pub(super) coordinates: FiniteVector<2>,
}

pub(super) fn named_point<'a>(
    names: &'a [FeaturePayloadName],
    scalars: &'a [FeaturePayloadScalar],
    name_field: &str,
    scalar_fields: &[String],
    operation_label: &str,
    construction_payload: &str,
) -> Option<NamedPoint<'a>> {
    let name = point_name(names, name_field, operation_label, construction_payload)?;
    let [first, second] = scalar_fields else {
        return None;
    };
    let find = |id: &String| {
        scalars.iter().rev().find(|s| {
            s.id == *id
                && s.operation_label == operation_label
                && s.payload.id() == construction_payload
        })
    };
    let (first, second) = (find(first)?, find(second)?);
    Some(NamedPoint {
        name,
        scalar_fields: [first.id.clone(), second.id.clone()],
        coordinates: [first.scalar.value(), second.scalar.value()].into(),
    })
}

pub(super) fn point_name<'a>(
    names: &'a [FeaturePayloadName],
    name_field: &str,
    operation_label: &str,
    construction_payload: &str,
) -> Option<&'a str> {
    let name = names.iter().rev().find(|name| name.id == name_field)?;
    (name.operation_label == operation_label && name.construction_payload == construction_payload)
        .then_some(())?;
    parse_sketch_point_name(name.frame.value())?;
    Some(name.frame.value())
}

pub(super) fn bit_identical_point_groups<'a, T>(
    points: &'a [T],
    key: impl Fn(&'a T) -> (&'a str, &'a str),
    coordinates: impl Fn(&T) -> FiniteVector<2>,
) -> Vec<(&'a T, Vec<&'a T>)> {
    let bits = |point: &T| coordinates(point).get().map(f64::to_bits);
    let mut witnesses = BTreeMap::<(&str, &str), Vec<&T>>::new();
    for point in points {
        witnesses.entry(key(point)).or_default().push(point);
    }
    points
        .iter()
        .filter_map(|point| {
            let witnesses = witnesses.remove(&key(point))?;
            witnesses
                .iter()
                .all(|witness| bits(witness) == bits(point))
                .then_some((point, witnesses))
        })
        .collect()
}
