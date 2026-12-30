// SPDX-License-Identifier: Apache-2.0
//! The feature that made a face alone.

use std::collections::HashMap;

use cadmpeg_ir::design::refs::EntityRef;

use super::{
    assert_no_design_findings, decode, identified_triangle, native_name, part_with_history,
    sldprt_with_body, with_history,
};
use crate::brep::attrib::NativeIdentity;

#[test]
fn a_feature_made_a_face_alone_where_every_list_of_the_face_names_it() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Boss" id="42"/><Feature Name="Loft" id="44"/></Keywords>"#,
        &[("moICE_c", "Boss", 42), ("moBlend_c", "Loft", 44)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let faces = cadmpeg_ir::examples::unit_cube().unwrap().geometry.faces;
    let list = |face: usize, producer: u32| NativeIdentity {
        target: faces[face].id.clone(),
        values: vec![74, producer, 100, 0, 1],
    };
    let identities = [list(0, 44), list(0, 44), list(1, 44), list(1, 42)];
    let persistent = crate::design_v11::Persistent {
        faces: &identities,
        ..super::no_ids()
    };
    let features: &HashMap<_, _> = &timeline.features_by_record;
    let names = crate::design_v11::names::Names::new(persistent, histories, features);
    let made = |makers: HashMap<_, _>| makers.into_keys().cloned().collect::<Vec<_>>();
    assert_eq!(names.makers(&faces).len(), 2);
    assert_eq!(made(names.lone_makers(&faces)), [faces[0].id.clone()]);
}

#[test]
fn a_decoded_face_keeps_only_its_native_name_where_the_flat_pattern_is_its_producer() {
    const KEYWORDS: &[u8] = br#"<Keywords><Feature Name="Row" Type="Sheet-Metal" id="6"/><Extrusion Name="Wall" Type="BossExtrude" id="7"/><Feature Name="Flat" Type="FlatPattern" id="9"/></Keywords>"#;
    const CLASSES: &[(&str, &str, u32)] = &[
        ("moSheetMetal_c", "Row", 6),
        ("moExtrusion_c", "Wall", 7),
        ("moFlatPattern_c", "Flat", 9),
    ];
    for (producer, stated) in [(6, true), (7, true), (9, false)] {
        let list = [48, producer, 0x6523_4178, 0, 2, 0];
        let ir = decode(&with_history(
            sldprt_with_body(&identified_triangle(&list, 41)),
            KEYWORDS,
            CLASSES,
        ));
        let face = EntityRef::Face(ir.geometry.faces[0].id.clone());
        let entry = &ir.design.names.entries()[&face];
        assert_eq!(entry.name.is_some(), stated, "{producer}");
        assert_eq!(entry.native, Some(native_name(&list.map(i64::from))));
        assert_no_design_findings(&ir);
    }
}
