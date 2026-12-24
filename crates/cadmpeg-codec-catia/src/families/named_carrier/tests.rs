// SPDX-License-Identifier: Apache-2.0
use std::collections::{HashMap, HashSet};

use super::{named_carriers, NamedCarrier};
use crate::wire::records::SourceExtent;

fn reals(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn b5_point(name: u32, x: f64) -> Vec<u8> {
    let mut bytes = vec![0xb5, 0x13, 0x02, 25];
    bytes.extend(name.to_le_bytes());
    bytes.push(0x80);
    bytes.extend(reals(&[x, 0.0, 0.0]));
    bytes
}

/// A consolidated record that moves the allocation address by one.
fn b2(class: u8, payload: &[u8]) -> Vec<u8> {
    let length = u8::try_from(payload.len()).expect("fixture length");
    let mut bytes = vec![0xb2, 0x13, class, length, 0x05];
    bytes.extend(payload);
    bytes
}

fn carriers(data: &[u8], names: &[u32]) -> HashMap<u32, NamedCarrier> {
    let names = names.iter().copied().collect::<HashSet<_>>();
    named_carriers(data, &SourceExtent::whole(data), &names)
}

fn point_x(carrier: Option<&NamedCarrier>) -> Option<f64> {
    match carrier? {
        NamedCarrier::Point(point) => Some(point.get().x),
        _ => None,
    }
}

#[test]
fn a_record_identity_names_a_framed_carrier() {
    let mut data = b5_point(9, 1.0);
    data.extend(b5_point(10, 2.0));
    let found = carriers(&data, &[10, 11]);
    assert_eq!(found.len(), 1);
    assert_eq!(point_x(found.get(&10)), Some(2.0));
}

#[test]
fn an_allocation_address_names_a_consolidated_carrier() {
    let mut data = b2(0x02, &reals(&[4.0, 0.0, 0.0]));
    data.extend(b2(
        0x0e,
        &reals(&[0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 5.0]),
    ));
    data.extend(b2(0x27, &[0x08, 0xef, 0x1d]));
    let found = carriers(&data, &[1, 2, 3]);
    assert_eq!(point_x(found.get(&1)), Some(4.0));
    let Some(NamedCarrier::Line { origin, direction }) = found.get(&2) else {
        panic!("line");
    };
    assert_eq!((origin.get().z, direction.as_raw().x), (1.0, 1.0));
    let Some(NamedCarrier::Plane(plane)) = found.get(&3) else {
        panic!("plane");
    };
    assert_eq!(plane.frame().axis().as_raw().z, 1.0);
}

#[test]
fn a_name_of_two_different_carriers_names_none() {
    let mut data = b5_point(9, 1.0);
    data.extend(b5_point(9, 1.0));
    assert_eq!(carriers(&data, &[9]).len(), 1);
    data.extend(b5_point(9, 2.0));
    assert!(carriers(&data, &[9]).is_empty());
}

#[test]
fn an_unresolved_name_does_not_change_the_carrier_of_a_record_identity() {
    let mut data = b2(0x02, &reals(&[4.0, 0.0, 0.0]));
    data.extend(b5_point(1, 1.0));
    for names in [&[1][..], &[1, 99]] {
        let found = carriers(&data, names);
        assert_eq!(found.len(), 1);
        assert_eq!(point_x(found.get(&1)), Some(1.0));
    }
}
