// SPDX-License-Identifier: Apache-2.0
use std::sync::Arc;

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{Reader, CARRIER_TYPE, SELECTION_TYPE};
use crate::metastream::IndexedRecordOffsets;
use crate::test_support::typed_reference_scopes::typed_reference;
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};

const SELECTION: u32 = 200;
const CARRIER: u32 = 300;
const TYPES: [(&str, u32); 3] = [
    SELECTION_TYPE,
    CARRIER_TYPE,
    ("00112233-4455-4677-8899-AABBCCDDEEFF", 0),
];

#[derive(Clone, Copy)]
struct Form {
    typed: bool,
    links: bool,
    flag: u8,
    count: u32,
}

const PLAIN: Form = Form {
    typed: false,
    links: true,
    flag: 1,
    count: 1,
};

fn selection(form: Form) -> Vec<u8> {
    let reference = if form.typed {
        typed_reference
    } else {
        push_marked_reference
    };
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"256", SELECTION);
    bytes.extend_from_slice(&[0; 10]);
    reference(&mut bytes, SELECTION + 3);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    lp_utf16(&mut bytes, "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d");
    lp_utf16(&mut bytes, "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e");
    for word in [2, 0, form.count] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    reference(&mut bytes, CARRIER);
    bytes.extend_from_slice(&[0; 8]);
    indexed_header(&mut bytes, *b"257", CARRIER);
    bytes.extend_from_slice(&[0; 10]);
    for value in [1.0_f64, 2.0, 3.0, 0.0, 0.0, -2.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for ends_link in [false, true] {
        if form.links {
            reference(&mut bytes, CARRIER + if ends_link { 3 } else { 5 });
        } else {
            bytes.push(0);
        }
        if !ends_link {
            bytes.push(0);
        }
    }
    bytes.push(form.flag);
    if form.flag == 0 {
        bytes.extend_from_slice(&[0; 128]);
    }
    reference(&mut bytes, CARRIER + 1);
    indexed_header(&mut bytes, *b"258", CARRIER + 1);
    bytes
}

fn line(form: Form) -> Option<AxisValue> {
    let bytes = selection(form);
    let reader = Reader {
        bytes: &bytes,
        offsets: Arc::new(IndexedRecordOffsets::build(&bytes)),
        types: TYPES
            .iter()
            .map(|(guid, version)| ((*guid).to_owned(), *version))
            .collect(),
    };
    reader.line(SELECTION)
}

#[test]
fn an_axis_selection_stores_its_line_in_centimeters() {
    let placed = Form { flag: 0, ..PLAIN };
    let datum = Form {
        links: false,
        ..PLAIN
    };
    let typed = Form {
        typed: true,
        ..placed
    };
    for form in [PLAIN, placed, datum, typed] {
        let line = line(form).expect("a stored line");
        assert_eq!(line.origin.get(), Point3::new(10.0, 20.0, 30.0));
        assert_eq!(*line.direction.as_raw(), Vector3::new(0.0, 0.0, -1.0));
    }
}

#[test]
fn an_axis_selection_of_another_layout_stores_no_line() {
    assert_eq!(line(Form { flag: 2, ..PLAIN }), None);
    assert_eq!(line(Form { count: 0, ..PLAIN }), None);
}
