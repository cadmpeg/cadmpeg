// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::appearance::{colors, display, elements, RGB};
use crate::test_support::{build_prt, xy_plane_surface};
use cadmpeg_ir::ids::{RegionId, ShellId};
use cadmpeg_ir::topology::{Body, Face, FaceLoops, Region, Sense, Shell};

fn model(neutral: Vec<u8>, display: Option<Vec<u8>>, mut ir: CadIr) -> (CadIr, Vec<LossNote>) {
    let mut sections = vec![(NEUTRAL, neutral)];
    if let Some(display) = display {
        sections.push((DISPLAY, display));
    }
    let scan = crate::container::scan_bytes_ok(build_prt("appearance", &sections));
    let definition = crate::decode::root_definition_id().unwrap();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        transfer(
            ctx,
            &scan,
            &definition,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut losses,
        )
        .unwrap();
    });
    (ir, losses)
}

fn neutral(rgb: &[[f64; 3]], rows: &[(Option<u8>, [u8; 2])]) -> Vec<u8> {
    let mut bytes = colors(rgb);
    bytes.extend(elements(rows));
    bytes
}

fn has(losses: &[LossNote], code: CreoLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.kind())
}

fn face(ir: &mut CadIr, id: &str, surface: u32) {
    let carrier = xy_plane_surface(surface);
    ir.geometry.faces.push(Face::new(
        FaceId::try_from(format!("creo:visibgeom:face#{id}")).unwrap(),
        ShellId::try_from("creo:visibgeom:shell#1".to_owned()).unwrap(),
        carrier.id.clone(),
        Sense::Forward,
        FaceLoops::unspecified(Vec::new()),
    ));
    if !ir.geometry.surfaces.iter().any(|row| row.id == carrier.id) {
        ir.geometry.surfaces.push(carrier);
    }
}

/// States the body of the shell that [`face`] names.
fn body(ir: &mut CadIr, kind: BodyKind) {
    numbered_body(ir, 1, kind);
}

fn numbered_body(ir: &mut CadIr, number: u32, kind: BodyKind) {
    let body = BodyId::try_from(format!("creo:visibgeom:body#{number}")).unwrap();
    let region = RegionId::try_from(format!("creo:visibgeom:region#{number}")).unwrap();
    let shell = ShellId::try_from(format!("creo:visibgeom:shell#{number}")).unwrap();
    ir.geometry.bodies.push(Body::new(body.clone(), kind));
    ir.geometry
        .regions
        .push(Region::new(region.clone(), body, vec![shell.clone()]));
    ir.geometry.shells.push(Shell::new(shell, region));
}

#[test]
fn rgb_replays_stay_inside_the_three_channel_field() {
    for (bytes, expected) in [
        (b"\x0f\xe5".as_slice(), Some([Some(1.0); 3])),
        (b"\x0f\xe4\x0f", Some([Some(1.0); 3])),
        (b"\x0d\xe5", Some([None; 3])),
        (b"\x18\xe5", Some([Some(0.0); 3])),
        (b"\x0f\x18\xe4", Some([Some(1.0), Some(0.0), Some(0.0)])),
        (b"\x18\xe4\x0f", Some([Some(0.0), Some(0.0), Some(1.0)])),
        (b"\x18\x0d\x0f", Some([Some(0.0), None, Some(1.0)])),
        (b"\xe5", None),
        (b"\x0f\x0f\xe5", None),
        (b"\x0f\xe0\x02ambient\0", None),
    ] {
        assert_eq!(triple(&mut View::over_retained(bytes), "rgb"), expected);
    }
}

#[test]
fn compact_constants_are_field_qualified() {
    for (bytes, name, expected) in [
        (b"\x0f".as_slice(), "diffuse", Some(Some(1.0))),
        (b"\x18", "transmission", Some(Some(0.0))),
        (b"\x0f", "ambient", Some(None)),
        (b"\x18", "rgb", Some(Some(0.0))),
        (b"\x18", "highlight", Some(None)),
        (b"\x18", "ambient", Some(None)),
        (b"\x0d", "rgb", Some(None)),
        (b"\xed", "rgb", None),
    ] {
        assert_eq!(
            scalar(&mut View::over_retained(bytes), name).map(|slot| slot.0),
            expected
        );
    }
}

#[test]
fn equal_sides_bind_only_a_unique_stored_face_reference() {
    let mut ir = CadIr::empty();
    face(&mut ir, "7", 11);
    let expected = AppearanceTarget::Face(ir.geometry.faces.first().unwrap().id.clone());
    let (ir, losses) = model(neutral(&[RGB], &[(Some(7), [0, 0])]), None, ir);
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    assert_eq!(
        ir.model.appearance_bindings.first().unwrap().target,
        expected.into()
    );
    assert!(!has(&losses, CreoLossCode::AppearanceElementUnresolved));
    assert_eq!(
        ir.model.appearances.first().unwrap().base_color,
        Color::new(1.0, 0.75, 0.5, 1.0)
    );
}

#[test]
fn the_first_slot_colors_a_face_of_a_solid_in_both_senses() {
    for sense in [Sense::Forward, Sense::Reversed] {
        let mut ir = CadIr::empty();
        body(&mut ir, BodyKind::Solid);
        face(&mut ir, "7", 7);
        let stored = ir.geometry.faces.first_mut().unwrap();
        stored.sense = sense;
        let expected = AppearanceTarget::Face(stored.id.clone());
        let (ir, losses) = model(neutral(&[RGB, [0.5; 3]], &[(Some(7), [1, 0xf6])]), None, ir);
        assert_eq!(ir.model.appearance_bindings.len(), 1);
        assert_eq!(
            ir.model.appearance_bindings.first().unwrap().target,
            expected.into()
        );
        assert_eq!(
            ir.model.appearances.first().unwrap().base_color,
            Color::new(0.5, 0.5, 0.5, 1.0)
        );
        assert!(!has(&losses, CreoLossCode::AppearanceElementUnresolved));
    }
}

#[test]
fn a_single_slot_colors_no_face_outside_a_solid() {
    for kind in [BodyKind::Sheet, BodyKind::General] {
        let mut ir = CadIr::empty();
        body(&mut ir, kind);
        face(&mut ir, "7", 7);
        let (ir, losses) = model(neutral(&[RGB], &[(Some(7), [0, 0xf6])]), None, ir);
        assert!(ir.model.appearance_bindings.is_empty());
        assert!(has(&losses, CreoLossCode::AppearanceElementUnresolved));
        assert!(has(&losses, CreoLossCode::AppearanceColorUnbound));
    }
}

#[test]
fn a_solid_does_not_settle_the_side_of_a_sheet_beside_it() {
    let mut ir = CadIr::empty();
    numbered_body(&mut ir, 1, BodyKind::Solid);
    numbered_body(&mut ir, 2, BodyKind::Sheet);
    face(&mut ir, "7", 7);
    face(&mut ir, "8", 8);
    let on_sheet = ir.geometry.faces.last_mut().unwrap();
    on_sheet.shell = ShellId::try_from("creo:visibgeom:shell#2".to_owned()).unwrap();
    let expected = AppearanceTarget::Face(ir.geometry.faces.first().unwrap().id.clone());
    let rows = [(Some(7), [0, 0xf6]), (Some(8), [0, 0xf6])];
    let (ir, losses) = model(neutral(&[RGB], &rows), None, ir);
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    assert_eq!(
        ir.model.appearance_bindings.first().unwrap().target,
        expected.into()
    );
    assert!(has(&losses, CreoLossCode::AppearanceElementUnresolved));
    assert!(!has(&losses, CreoLossCode::AppearanceColorUnbound));
}

#[test]
fn a_solid_does_not_settle_other_unequal_slots_or_owners() {
    for rows in [
        vec![(Some(7), [0xf6, 0])],
        vec![(Some(7), [0, 1])],
        vec![(Some(7), [2, 0xf6])],
        vec![(Some(9), [0, 0xf6])],
        vec![(Some(7), [0, 0xf6]), (Some(7), [1, 0xf6])],
        vec![(Some(8), [0, 0xf6])],
    ] {
        let mut ir = CadIr::empty();
        body(&mut ir, BodyKind::Solid);
        face(&mut ir, "7", 7);
        face(&mut ir, "8:a", 8);
        face(&mut ir, "8:b", 8);
        let (ir, losses) = model(neutral(&[RGB, [0.5; 3]], &rows), None, ir);
        assert!(ir.model.appearance_bindings.is_empty());
        assert!(has(&losses, CreoLossCode::AppearanceElementUnresolved));
    }
}

#[test]
fn split_faces_never_select_the_first_instance() {
    let mut ir = CadIr::empty();
    face(&mut ir, "7:a", 7);
    face(&mut ir, "7:b", 7);
    let (ir, losses) = model(neutral(&[RGB], &[(Some(7), [0, 0])]), None, ir);
    assert!(ir.model.appearance_bindings.is_empty());
    assert!(has(&losses, CreoLossCode::AppearanceColorUnbound));
    assert!(has(&losses, CreoLossCode::AppearanceElementUnresolved));
}

#[test]
fn unknown_items_sides_and_indices_get_no_binding() {
    for rows in [
        vec![(Some(9), [0, 0])],
        vec![(None, [1, 0xf6])],
        vec![(Some(7), [0, 1])],
        vec![(Some(7), [0, 0xf6])],
        vec![(Some(7), [0, 0]), (Some(7), [1, 0xe4])],
    ] {
        let mut ir = CadIr::empty();
        face(&mut ir, "7", 7);
        let (ir, losses) = model(neutral(&[RGB], &rows), None, ir);
        assert!(ir.model.appearance_bindings.is_empty());
        assert!(has(&losses, CreoLossCode::AppearanceElementUnresolved));
    }
}

#[test]
fn names_require_one_complete_equal_color() {
    for (rgb, name_rgb, matched) in [
        (vec![RGB], RGB, true),
        (vec![RGB, RGB], RGB, false),
        (vec![RGB], [0.25; 3], false),
    ] {
        let (ir, losses) = model(
            neutral(&rgb, &[(None, [0, 0xf6])]),
            Some(display(name_rgb, "stored label")),
            CadIr::empty(),
        );
        assert_eq!(
            ir.model.appearances.first().unwrap().name.as_deref(),
            matched.then_some("stored label")
        );
        assert_eq!(has(&losses, CreoLossCode::AppearanceNameInferred), matched);
        assert_eq!(
            has(&losses, CreoLossCode::AppearanceNameUnresolved),
            !matched
        );
    }
}

#[test]
fn compact_zero_channels_give_an_opaque_base_color() {
    for (rgb, expected) in [
        (b"\x0f\x18\xe4".as_slice(), Color::new(1.0, 0.0, 0.0, 1.0)),
        (b"\x18\xe4\x0f", Color::new(0.0, 0.0, 1.0, 1.0)),
        (b"\x18\xe5", Color::new(0.0, 0.0, 0.0, 1.0)),
    ] {
        let mut bytes = neutral(&[[0.25; 3]], &[(None, [0, 0xf6])]);
        let needle = b"color_rgb\0\xf8\x03".as_slice();
        let start = cadmpeg_core::bytes::find(&bytes, needle)
            .unwrap()
            .checked_add(needle.len())
            .unwrap();
        let next = b"\xe0\x02ambient\0".as_slice();
        let end = cadmpeg_core::bytes::find(&bytes, next).unwrap();
        bytes.splice(start..end, rgb.iter().copied());
        let (ir, losses) = model(bytes, None, CadIr::empty());
        assert_eq!(ir.model.appearances.first().unwrap().base_color, expected);
        assert!(!has(&losses, CreoLossCode::AppearanceComponentUnresolved));
    }
}

#[test]
fn an_unread_third_row_keeps_two_colors_but_cannot_prove_a_unique_name() {
    let mut bytes = colors(&[RGB, [0.25; 3], [0.5; 3]]);
    bytes.truncate(bytes.len().checked_sub(1).unwrap());
    bytes.extend(elements(&[(None, [0, 0xf6])]));
    let (ir, losses) = model(bytes, Some(display(RGB, "label")), CadIr::empty());
    assert_eq!(
        ir.model.appearances.first().unwrap().base_color,
        Color::new(1.0, 0.75, 0.5, 1.0)
    );
    assert!(ir.model.appearances.first().unwrap().name.is_none());
    assert!(has(&losses, CreoLossCode::AppearanceTableUnread));
    assert!(has(&losses, CreoLossCode::AppearanceNameUnresolved));
}

#[test]
fn no_default_color_replaces_unread_channels_or_transmission() {
    for name in ["color_rgb", "transmission"] {
        let mut bytes = neutral(&[RGB], &[(None, [0, 0xf6])]);
        let needle = if name == "color_rgb" {
            b"color_rgb\0\xf8\x03".as_slice()
        } else {
            b"transmission\0"
        };
        let start = cadmpeg_core::bytes::find(&bytes, needle)
            .unwrap()
            .checked_add(needle.len())
            .unwrap();
        bytes.splice(start..start.checked_add(9).unwrap(), [0x0d]);
        let (ir, losses) = model(bytes, None, CadIr::empty());
        assert!(ir.model.appearances.first().unwrap().base_color.is_none());
        assert!(has(&losses, CreoLossCode::AppearanceComponentUnresolved));
    }
    let (ir, losses) = model(
        neutral(&[[0.0; 3]], &[(None, [0, 0xf6])]),
        None,
        CadIr::empty(),
    );
    assert_eq!(
        ir.model.appearances.first().unwrap().base_color,
        Color::new(0.0, 0.0, 0.0, 1.0)
    );
    assert!(!has(&losses, CreoLossCode::AppearanceComponentUnresolved));
}

#[test]
fn truncated_tables_and_repeated_fields_are_reported() {
    for bytes in [
        b"\xe0\x00color_tab\0\xf8\x7f\xe0\x00element_colors\0\xf2\xf8".to_vec(),
        [
            colors(&[RGB]),
            colors(&[RGB]),
            elements(&[(None, [0, 0xf6])]),
        ]
        .concat(),
        [
            colors(&[RGB]),
            elements(&[(None, [0, 0xf6])]),
            elements(&[(None, [0, 0xf6])]),
        ]
        .concat(),
    ] {
        let (ir, losses) = model(bytes, None, CadIr::empty());
        assert!(ir.model.appearance_bindings.is_empty());
        assert!(has(&losses, CreoLossCode::AppearanceTableUnread));
    }
}

#[test]
fn empty_references_and_null_tables_assign_no_color() {
    for bytes in [
        neutral(&[RGB], &[(None, [0xf6, 0xf6])]),
        b"\xe0\x00colors\0\xe1\xe0\x00element_colors\0\xe1".to_vec(),
    ] {
        let (ir, losses) = model(bytes, None, CadIr::empty());
        assert!(ir.model.appearances.is_empty());
        assert!(!has(&losses, CreoLossCode::AppearanceElementUnresolved));
        assert!(!has(&losses, CreoLossCode::AppearanceTableUnread));
    }
}

#[test]
fn a_nonempty_surface_property_does_not_bind_an_empty_property_color() {
    let mut bytes = neutral(&[RGB], &[(None, [0, 0xf6])]);
    let marker = b"surfprop_ptr\0";
    let start = cadmpeg_core::bytes::find(&bytes, marker)
        .unwrap()
        .checked_add(marker.len())
        .unwrap();
    *bytes.get_mut(start).unwrap() = 0xe2;
    let (ir, losses) = model(bytes, None, CadIr::empty());
    assert!(ir.model.appearance_bindings.is_empty());
    assert!(has(&losses, CreoLossCode::AppearanceTableUnread));
}

#[test]
fn a_damaged_display_label_does_not_cost_a_referenced_color() {
    let mut label = display(RGB, "color");
    label.pop();
    let (ir, losses) = model(
        neutral(&[RGB], &[(None, [0, 0xf6])]),
        Some(label),
        CadIr::empty(),
    );
    assert_eq!(
        ir.model.appearances.first().unwrap().base_color,
        Color::new(1.0, 0.75, 0.5, 1.0)
    );
    assert!(ir.model.appearances.first().unwrap().name.is_none());
    assert!(has(&losses, CreoLossCode::AppearanceNameUnresolved));
}

#[test]
fn a_compressed_body_is_not_scanned_as_plain_color_records() {
    let mut bytes = b"\x1f\x9d\x10".to_vec();
    bytes.extend(neutral(&[RGB], &[(None, [0, 0xf6])]));
    let (ir, losses) = model(bytes, None, CadIr::empty());
    assert!(ir.model.appearances.is_empty());
    assert!(has(&losses, CreoLossCode::AppearanceTableUnread));
}

#[test]
fn a_surface_identifier_alone_does_not_establish_a_face_owner() {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(xy_plane_surface(7));
    let (ir, losses) = model(neutral(&[RGB], &[(Some(7), [0, 0])]), None, ir);
    assert!(ir.model.appearance_bindings.is_empty());
    assert!(has(&losses, CreoLossCode::AppearanceElementUnresolved));
    assert!(has(&losses, CreoLossCode::AppearanceColorUnbound));
}

#[test]
fn only_an_undefined_part_owner_charges_the_owner_assumption() {
    for owner in [None, Some(7)] {
        let mut ir = CadIr::empty();
        face(&mut ir, "7", 7);
        let (ir, losses) = model(neutral(&[RGB], &[(owner, [0, 0])]), None, ir);
        assert_eq!(ir.model.appearance_bindings.len(), 1);
        let assumed = CreoLossCode::AppearancePartOwnerAssumed.kind();
        let named = losses
            .iter()
            .filter(|loss| loss.code == assumed)
            .map(|loss| loss.entity.as_deref())
            .collect::<Vec<_>>();
        let binding = ir.model.appearance_bindings[0].id.as_str();
        let expected = owner.is_none().then_some(Some(binding));
        assert_eq!(named, expected.into_iter().collect::<Vec<_>>());
        assert!(!has(&losses, CreoLossCode::AppearanceColorUnbound));
    }
}

#[test]
fn unowned_colors_are_reported_for_absent_null_and_empty_element_tables() {
    for element_table in [
        Vec::new(),
        b"\xe0\x00element_colors\0\xe1".to_vec(),
        elements(&[]),
        elements(&[(None, [0xf6, 0xf6])]),
    ] {
        let mut bytes = colors(&[RGB]);
        bytes.extend(element_table);
        let (ir, losses) = model(bytes, None, CadIr::empty());
        assert!(ir.model.appearances.is_empty());
        assert!(has(&losses, CreoLossCode::AppearanceColorUnbound));
    }
}

#[test]
fn equal_side_indices_can_select_the_second_stored_color() {
    let mut ir = CadIr::empty();
    face(&mut ir, "7", 7);
    let (ir, losses) = model(neutral(&[RGB, [0.5; 3]], &[(Some(7), [1, 1])]), None, ir);
    assert_eq!(
        ir.model.appearances.first().unwrap().base_color,
        Color::new(0.5, 0.5, 0.5, 1.0)
    );
    assert!(!has(&losses, CreoLossCode::AppearanceElementUnresolved));
}

#[test]
fn element_index_e4_is_literal_one_instead_of_rgb_replay() {
    for (indices, bound) in [([1, 0xe4], true), ([0, 0xe4], false)] {
        let mut ir = CadIr::empty();
        face(&mut ir, "7", 7);
        let (ir, losses) = model(neutral(&[RGB, [0.5; 3]], &[(Some(7), indices)]), None, ir);
        assert_eq!(ir.model.appearance_bindings.len(), usize::from(bound));
        assert_eq!(
            has(&losses, CreoLossCode::AppearanceElementUnresolved),
            !bound
        );
        if bound {
            assert_eq!(
                ir.model.appearances.first().unwrap().base_color,
                Color::new(0.5, 0.5, 0.5, 1.0)
            );
        }
    }
}

#[test]
fn elements_without_a_binding_share_one_note_per_reason() {
    let mut ir = CadIr::empty();
    face(&mut ir, "7", 7);
    let rows = [
        (Some(7), [0, 0xf6]),
        (Some(8), [0, 0xf6]),
        (Some(9), [0, 0]),
        (Some(10), [0, 0]),
    ];
    let (_, losses) = model(neutral(&[RGB], &rows), None, ir);
    let notes: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == CreoLossCode::AppearanceElementUnresolved.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(
        notes,
        [
            "2 colored elements have no single readable color row: 7, 8",
            "2 colored elements name no unique model item: 9, 10",
        ]
    );
}
