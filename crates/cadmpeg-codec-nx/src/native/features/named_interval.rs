// SPDX-License-Identifier: Apache-2.0
//! Name intervals of reconstructed payloads and the named points in them.

use std::collections::BTreeMap;

use super::payload_name::FeaturePayloadName;
use super::{parse_sketch_point_name, FeatureConstructionPayload, FeaturePayloadScalar};
use cadmpeg_ir::units::FiniteVector;

/// The bytes from one name field to the next, or to the end of the payload.
pub(super) struct NameInterval<'a> {
    pub(super) name: &'a FeaturePayloadName,
    pub(super) end: u64,
}

impl NameInterval<'_> {
    /// The records of one payload that lie inside this interval, in offset
    /// order.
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

/// The name intervals of `payload` in offset order.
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
        end: names
            .get(ordinal + 1)
            .map_or(end, |next| next.frame.offset()),
    })
}

/// The `Point<positive decimal>` name that opens a record of one payload.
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

/// The two scalars of a point record that states exactly two.
pub(super) fn point_scalars<'a>(
    scalars: &'a [FeaturePayloadScalar],
    scalar_fields: &[String],
    operation_label: &str,
    construction_payload: &str,
) -> Option<[&'a FeaturePayloadScalar; 2]> {
    let [first, second] = scalar_fields else {
        return None;
    };
    let find = |id: &String| {
        scalars
            .iter()
            .rev()
            .find(|scalar| scalar.id == *id)
            .filter(|scalar| {
                scalar.operation_label == operation_label
                    && scalar.payload.id() == construction_payload
            })
    };
    Some([find(first)?, find(second)?])
}

/// Groups the points of one operation and name, in order of first appearance.
/// A name whose points disagree in any coordinate bit gives no group.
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
