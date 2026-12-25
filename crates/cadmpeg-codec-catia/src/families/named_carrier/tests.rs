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

fn carriers(data: &[u8], names: &[u32]) -> HashMap<u32, NamedCarrier> {
    let names = names.iter().copied().collect::<HashSet<_>>();
    named_carriers(data, &SourceExtent::whole(data), &names)
}

#[test]
fn a_name_of_two_different_carriers_names_none() {
    let mut data = b5_point(9, 1.0);
    data.extend(b5_point(9, 1.0));
    assert_eq!(carriers(&data, &[9]).len(), 1);
    data.extend(b5_point(9, 2.0));
    assert!(carriers(&data, &[9]).is_empty());
}
