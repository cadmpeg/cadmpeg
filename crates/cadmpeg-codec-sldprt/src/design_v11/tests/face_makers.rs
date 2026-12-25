// SPDX-License-Identifier: Apache-2.0
//! The feature that made a face alone.

use std::collections::HashMap;

use super::part_with_history;
use crate::brep::attrib::NativeIdentity;

/// A face can hold several stored lists. One feature made it alone where every
/// list names that feature.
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
