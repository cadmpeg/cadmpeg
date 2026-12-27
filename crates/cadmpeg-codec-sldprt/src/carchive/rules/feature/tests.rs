//! Byte-level tests of the feature rules.

mod bend_table;
mod display_objects;
mod fillet_entries;
mod long_strings;
mod passed_bytes;
mod plane_geometry;
mod point_references;
mod shell;
mod stated_counts;
mod surface_extension;

mod bounding_box_bodies;
mod cut_list;
mod display_objects;
mod table_pattern;

#[test]
fn a_temporary_axis_reference_names_the_feature_of_its_component() {
    use super::pattern;
    use crate::carchive::reader::{Ptr, V};

    let object = |class: &str, value| Ptr::Obj {
        class: class.into(),
        value,
    };
    let feature = || object("moCompBodyFeature_c", V::map([("fid", V::from(33_u32))]));
    let axis = |value| pattern::turned_axis(&object("moTempAxisRef_w", value));
    let named = Some(crate::carchive::reader::WalkedEntity::Axis(33));
    assert_eq!(axis(V::from(feature())), named);
    let placed = V::List(vec![V::from(feature()), V::None]);
    assert_eq!(axis(placed), named);
    let face = object("moCompFace_c", V::None);
    assert_eq!(axis(V::from(face)), None);
    assert_eq!(pattern::turned_axis(&feature()), None);
}

/// A component in a context names a feature of another part.
#[test]
fn a_temporary_axis_in_a_context_names_no_feature_of_the_part() {
    use super::pattern;
    use crate::carchive::reader::{Ptr, Trace, V};

    let feature = Ptr::Obj {
        class: "moCompBodyFeature_c".into(),
        value: V::map([("fid", V::from(8_u32))]),
    };
    let axis = Ptr::Obj {
        class: "moTempAxisRef_w".into(),
        value: V::from(feature),
    };
    crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
        for (class, at, known) in [
            ("moContextChainComponent_c", 4, true),
            ("moUnitComponent_c", 12, true),
            ("moContextChainComponent_c", 14, false),
        ] {
            reader.trace.push(Trace {
                class: class.into(),
                body: at + 2,
                at,
            });
            let named = pattern::own_turned_axis(reader, 10, &axis);
            assert_eq!(named.is_some(), known);
        }
    });
}

#[test]
fn an_imported_graphics_feature_holds_its_mesh() {
    use super::note_imported_mesh;
    use crate::carchive::reader::{MeshSource, V};

    crate::test_support::carchive::read_with(&[0; 8], None, |reader| {
        note_imported_mesh(reader, &V::map([("oid", V::from(26_u32))]));
        note_imported_mesh(reader, &V::None);
        assert_eq!(reader.mesh_sources, [(26, MeshSource::Held)]);
    });
}

#[test]
fn the_seeds_of_a_fill_pattern_are_its_first_list() {
    use super::{is_empty_list, seed_list};
    use crate::carchive::reader::{Ptr, V};

    let object = |class: &str, entries: usize| Ptr::Obj {
        class: class.into(),
        value: V::List(vec![V::None; entries]),
    };
    let parts = [
        object("moPMarkRecord_c", 7),
        object("suObList", 1),
        object("suObList", 0),
    ];
    assert_eq!(seed_list(&parts), Some(&parts[1]));
    assert_eq!(seed_list(&parts[..1]), None);
    assert!(!is_empty_list(&parts[1]));
    assert!(is_empty_list(&parts[2]));
}

/// The dimensions after the reference that gives the direction are those of the layout.
#[test]
fn the_size_of_a_seed_stands_before_the_references_of_a_fill_pattern() {
    use super::before_references;
    use crate::carchive::reader::{Ptr, V};

    let list = Ptr::Obj {
        class: "suObList".into(),
        value: V::List(Vec::new()),
    };
    let line = Ptr::Ref {
        index: 7,
        class: Some("moLineRef_w".into()),
    };
    assert!(before_references(std::slice::from_ref(&list)));
    assert!(!before_references(&[list, line]));
}
