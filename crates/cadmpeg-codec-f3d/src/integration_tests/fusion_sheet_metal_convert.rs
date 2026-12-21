// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API save of a plate converted to sheet metal.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, picks, wire};
use crate::F3dCodec;

#[test]
fn a_converted_plate_states_the_face_that_stays_in_place() {
    let bytes = include_bytes!("../../../../corpus/f3d/convert_to_sheet_metal.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let sheet = operation(feature(&ir, "ConvertToSheetMetal1"), "sheet_metal");
    assert_eq!(sheet["kind"]["kind"], "convert", "{sheet}");
    let convert = &sheet["kind"]["value"];
    assert_eq!(convert["from"]["kind"], "thin_solid", "{sheet}");
    let fixed = picks(&convert["fixed"]);
    let second = picks(&sheet["source_settings"]["f3d:convert_second_face"]["value"]);
    assert_eq!((fixed.len(), second.len()), (1, 1), "{sheet}");
    assert_ne!(fixed[0], second[0]);
}
