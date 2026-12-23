// SPDX-License-Identifier: Apache-2.0
use super::{read, row, Proxies};
use crate::native::named_records::NamedRecords;
use crate::native::object_layer::ObjectLayer;
use crate::test_support::test_constraint::{product, Carrier, Stored, PICKED_POINT, PROXIES};
use crate::test_support::with_service_context;

fn table_row(cells: &[u32], wide: bool, trailing: usize) -> Vec<u8> {
    let count = u16::try_from(cells.len()).expect("fixture cells");
    let mut body = vec![0; 9];
    body.extend([0x04, 0x00, 50, 0, 0, 0, 0x01]);
    body.extend(count.to_le_bytes());
    if wide {
        body.extend([0, 0]);
    }
    for cell in cells {
        body.extend(cell.to_le_bytes());
    }
    body.extend([0, 0, 1, 0, 4, 0, 100, 0, 0, 0]);
    body.extend(vec![0; trailing]);
    let mut bytes = vec![0x02, 0x00, 1, 0, 0, 0];
    bytes.extend(
        u32::try_from(body.len())
            .expect("fixture length")
            .to_le_bytes(),
    );
    bytes.extend(body);
    bytes
}

#[test]
fn a_row_names_its_carrier_after_a_narrow_or_a_wide_cell_count() {
    for bytes in [
        table_row(&[7], false, 0),
        table_row(&[7], true, 2),
        table_row(&[7], true, 6),
        table_row(&[7, 8, 9], false, 0),
    ] {
        assert_eq!(row(&bytes, 0), Some((50, 100, bytes.len())));
    }
}

#[test]
fn a_row_with_another_shape_is_not_a_row() {
    assert_eq!(row(&table_row(&[7], false, 1), 0), None);
    let mut truncated = table_row(&[7], false, 0);
    truncated.pop();
    assert_eq!(row(&truncated, 0), None);
    let mut other = table_row(&[7], false, 0);
    other[25] = 0x02;
    assert_eq!(row(&other, 0), None);
}

/// The descriptor of an element is a stored identity, or one byte for a proxy
/// that has lost its element.
#[test]
fn a_proxy_states_its_point_without_an_element() {
    let families = [("_Reference", vec![3], Carrier::Missing)];
    let data = product(2, &Stored::of_type(16, &[]), &families);
    let start = memchr::memmem::find(&data, &[0xa5, 0x0d, 0, 0, 0]).expect("a point");
    let point = &data[start..start + 38];
    for element in [&[0xfe][..], &[0x80, 0xff, 0xff, 0xff, 0xff, 0xe6]] {
        let head = [0x38, 0x39, 0x85, 0x86, 0xea, 50, 0, 0, 0];
        let body = [&[0x08][..], &head, element, &[0x81], point].concat();
        let proxy = super::proxy(&body).expect("a proxy");
        assert_eq!(proxy.element, None);
        assert_eq!(proxy.point.get().z, PICKED_POINT[2]);
    }
}

/// The bytes of a second proxy in an attached stream are no record of the
/// graph that names the proxy class.
#[test]
fn a_proxy_outside_the_graph_of_the_proxy_class_is_not_read() {
    let families = [
        ("_Reference", vec![3], Carrier::Missing),
        ("_Related", vec![5], Carrier::Missing),
    ];
    let mut data = product(2, &Stored::of_type(4, &[]), &families);
    let stored = proxies(&data);
    assert_eq!(stored.stored.values().flatten().count(), 2);
    let (first, _) = PROXIES;
    let at = memchr::memmem::find(&data, &[&[0xea][..], &first.to_le_bytes()].concat())
        .expect("a proxy identity");
    let start = memchr::memmem::rfind(&data[..at], &[0x7c, 0x05]).expect("a proxy record");
    let length = usize::from(data[start + 2]);
    let mut copy = data[start..start + length].to_vec();
    let side = memchr::memmem::rfind(&copy, &[0xa5, 0x0d, 0, 0, 0]).expect("a point") + 5;
    copy[side] = 1;
    data.extend(copy);
    assert_eq!(proxies(&data), stored);
}

fn proxies(data: &[u8]) -> Proxies {
    with_service_context(|ctx| {
        let layer = ObjectLayer::unplaced(ctx, data)?;
        let named = NamedRecords::of(
            data,
            &layer.catalogs,
            &layer.object_graphs,
            &layer.entity_records,
        );
        read(ctx, data, &named)
    })
    .expect("read the proxies")
}

#[test]
fn a_proxy_reads_big_endian_short_and_unlinked_point_forms() {
    let head = [0x08, 0x38, 0x39, 0x85, 0x86, 0xea, 50, 0, 0, 0, 0xfe];
    let coords = [1.5_f64, -2.25, 3.75];
    let mut a501 = [0xa5, 0x01, 0, 0, 0].to_vec();
    a501.extend((-1_i32).to_le_bytes());
    for coord in coords {
        a501.extend(coord.to_be_bytes());
    }
    a501.extend(50_u32.to_le_bytes());
    a501.push(0xfe);

    let mut a10b = [0xa1, 0x0b, 0, 0, 0].to_vec();
    a10b.extend(1_i32.to_le_bytes());
    for coord in coords {
        a10b.extend(coord.to_le_bytes());
    }
    a10b.push(0xfe);

    let mut a101 = [0xa1, 0x01, 0, 0, 0].to_vec();
    a101.extend(0_i32.to_le_bytes());
    for coord in coords {
        a101.extend(coord.to_be_bytes());
    }
    a101.push(0xfe);

    for (point, expected_side, with_link_count) in
        [(&a501, -1, true), (&a10b, 1, false), (&a101, 0, false)]
    {
        let mut body = head.to_vec();
        if with_link_count {
            body.push(0x81);
        }
        body.extend(point);
        let parsed = super::proxy(&body).expect("a proxy");
        assert_eq!(parsed.side, expected_side);
        let got = parsed.point.get();
        assert_eq!([got.x, got.y, got.z], coords);
    }
}
