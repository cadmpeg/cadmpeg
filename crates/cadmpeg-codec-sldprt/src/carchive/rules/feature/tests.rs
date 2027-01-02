//! Byte-level tests of the feature rules.

mod bend_table;
mod fillet_entries;
mod long_strings;
mod modeled_thread;
mod passed_bytes;
mod plane_geometry;
mod point_references;
mod reference_dimension;
mod shell;
mod stated_counts;
mod surface_extension;

mod bounding_box_bodies;
mod cut_list;
mod display_objects;
mod entity_groups;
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

#[test]
fn class_declaration_queries_reject_invalid_schema_words() {
    use super::{class_bytes_at, class_name_at, isclass};
    use crate::carchive::rules::refs::hop_at;
    use crate::test_support::carchive::read_with;

    let invalid = b"\xff\xff\xff\xff\x0c\x00moCompEdge_c";
    read_with(invalid, None, |reader| {
        assert_eq!(class_bytes_at(reader, 0), Ok(None));
        assert_eq!(class_name_at(reader, 0), Ok(None));
        assert_eq!(isclass(reader, 0, &["moCompEdge_c"]), Ok(false));
        assert!(!hop_at(reader, 0));
    });
}

#[test]
fn detailcabinet_short_tail_keeps_stream_version_and_records_assumption() {
    use super::detailcabinet;
    use crate::test_support::carchive::{
        named_feature_object, read_with_classes, AFTER_NAMED_OBJECT,
    };
    use std::collections::HashMap;

    for extra_zeros in [0_usize, 4] {
        let mut bytes = named_feature_object(true, true);
        bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
        bytes.extend(vec![0; extra_zeros]);
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&0.5_f64.to_le_bytes());
        bytes.extend_from_slice(&1.5_f64.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        let classes = HashMap::from([(1, "moNodeName_c".into())]);
        read_with_classes(&bytes, classes, 2, Some(17_000), |reader| {
            detailcabinet(reader).expect("detailcabinet succeeds");
            assert_eq!(reader.ver, Some(17_000));
            if extra_zeros == 0 {
                assert!(
                    reader
                        .layout_assumptions
                        .iter()
                        .any(|note| note.contains("assume feature block tail length 64")),
                    "{:?}",
                    reader.layout_assumptions
                );
            } else {
                assert!(
                    reader.layout_assumptions.is_empty(),
                    "{:?}",
                    reader.layout_assumptions
                );
            }
        });
    }
}

#[test]
fn scale_tail_records_scaled_body_ids() {
    use super::scale_tail;
    use crate::test_support::carchive::read_with_classes;
    use cadmpeg_test_support::bytes::push_fields;
    use std::collections::HashMap;

    let mut bytes = Vec::new();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    for factor in [2.0_f64, 2.0, 2.0] {
        bytes.extend_from_slice(&factor.to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes()); // Centroid
    bytes.extend_from_slice(&0_u16.to_le_bytes()); // zero
    bytes.extend_from_slice(&1_u16.to_le_bytes()); // 1 body
    push_fields(&mut bytes, "00 00 u32:1 u32:42");
    read_with_classes(&bytes, HashMap::new(), 2, Some(17_000), |reader| {
        scale_tail(reader, Some("Scale1")).expect("scale tail");
        assert_eq!(reader.scale_tails.len(), 1);
        assert_eq!(reader.scale_tails[0].scale.bodies, Some(vec![42]));
    });
}

#[test]
fn a_thin_specification_keeps_its_wall_type_and_whether_it_displays_its_caps() {
    use super::thinspec;
    use crate::test_support::carchive::read_with_classes;
    use std::collections::HashMap;

    for wall in 0..4_u32 {
        for (thickness, caps) in [(0.0_f64, true), (0.0, false), (0.007, true)] {
            let mut bytes = vec![0; 4];
            bytes.extend_from_slice(&6_u32.to_le_bytes());
            bytes.extend_from_slice(&thickness.to_le_bytes());
            bytes.extend_from_slice(&0.0_f64.to_le_bytes());
            bytes.extend_from_slice(&wall.to_le_bytes());
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            let display: u16 = if caps { 5 } else { 0 };
            bytes.extend_from_slice(&display.to_le_bytes());
            bytes.extend_from_slice(&[0; 12]);
            read_with_classes(&bytes, HashMap::new(), 9, None, |reader| {
                thinspec(reader).expect("a thin specification");
                assert_eq!(reader.p, bytes.len());
                assert_eq!(reader.thin_walls, [(0, wall)]);
                assert_eq!(reader.wall_caps, if caps { vec![0] } else { Vec::new() });
            });
        }
    }
}

#[test]
fn scale_tail_records_nothing_for_an_unstated_factor() {
    use super::scale_tail;
    use crate::test_support::carchive::read_with_classes;
    use cadmpeg_test_support::bytes::push_fields;
    use std::collections::HashMap;

    for unstated in [0.0_f64, f64::NAN] {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        for factor in [2.0, unstated, 2.0] {
            bytes.extend_from_slice(&factor.to_le_bytes());
        }
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        push_fields(&mut bytes, "00 00 u32:1 u32:42");
        read_with_classes(&bytes, HashMap::new(), 2, Some(17_000), |reader| {
            scale_tail(reader, Some("Scale1")).expect("scale tail");
            assert!(reader.scale_tails.is_empty());
        });
    }
}
