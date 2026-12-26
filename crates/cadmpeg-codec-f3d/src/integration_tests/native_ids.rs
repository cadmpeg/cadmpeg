// SPDX-License-Identifier: Apache-2.0

use cadmpeg_f3d_native::ids::{
    decode_identity_key_component, native_design_feature_timeline_id_in_stream,
    native_design_type_id, native_scope, SCHEME_PREFIX,
};

#[test]
fn native_ids_escape_archive_names_without_losing_the_raw_stream() {
    let entry = "Simulation Case/Design:1/MetaStream%20.dat";
    let id = native_design_type_id(entry, 10);
    assert_eq!(
        id,
        "f3d:Simulation%20Case/Design%3A1/MetaStream%2520.dat:design-type#10"
    );
    let encoded = native_scope(entry)
        .strip_prefix(SCHEME_PREFIX)
        .expect("native scheme")
        .to_owned();
    assert_eq!(
        decode_identity_key_component(&encoded).as_deref(),
        Some(entry)
    );
    assert_eq!(
        crate::writer::patch::records::native_stream(&id, ":design-type#").expect("writer stream"),
        entry
    );
    assert_eq!(
        native_design_feature_timeline_id_in_stream(&native_scope(entry), 20),
        "f3d:Simulation%20Case/Design%3A1/MetaStream%2520.dat:design-feature-timeline#20"
    );
}
