// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::surface::owners::{SurfaceOwner, SurfaceRowOwner};

#[test]
fn a_body_joins_only_one_complete_unambiguous_stored_surface_owner() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut scan = crate::test_support::empty_container_scan();
    for (index, face) in ir.geometry.faces.iter_mut().enumerate() {
        let id = u32::try_from(index).unwrap();
        face.surface =
            cadmpeg_ir::ids::SurfaceId::mint(format!("creo:visibgeom:surface#{id}")).unwrap();
        scan.surfaces.row_owners.push(SurfaceRowOwner {
            surface_id: id,
            owner: SurfaceOwner::Body(0x00f5_8170),
            offset: index,
        });
    }
    let expected = ir.geometry.bodies.first().unwrap().id.clone();
    assert_eq!(bodies(&scan, &ir), BTreeMap::from([(368, expected)]));
    let last = scan.surfaces.row_owners.pop().unwrap();
    assert!(bodies(&scan, &ir).is_empty());
    scan.surfaces.row_owners.push(SurfaceRowOwner {
        owner: SurfaceOwner::Body(369),
        ..last.clone()
    });
    assert!(bodies(&scan, &ir).is_empty());
    scan.surfaces.row_owners.push(last);
    assert!(bodies(&scan, &ir).is_empty());
}

#[test]
fn a_material_assignment_requires_its_stored_body_identifier() {
    for identified in [true, false] {
        let mut bytes = b"\xe0\x00attributes\0\xf8\x01\xf7\x01\xfb\xe3\xe0\x0aname\0PTC_ASSIGNED_MATERIAL\0\xe0\x00value\0\xe2\xe0\x01type\0\x33\xe0\x0avalue(s_val)\0steel\0\xe0\x01ref_id\0\xf1".to_vec();
        bytes.extend_from_slice(if identified { b"\x81\x70" } else { b"\xf6" });
        bytes.extend_from_slice(b"\xe0\x01ref_type\0\x62\xe0\x0aref_name\0\xe1\xe0\x0aunit\0\xe1\xe0\x01designated\0\x00\xf1\xf7\x01");
        let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
            "metadata",
            &[("NeuPrtSld", bytes)],
        ));
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        for (index, face) in ir.geometry.faces.iter_mut().enumerate() {
            let surface_id = u32::try_from(index).unwrap();
            face.surface =
                cadmpeg_ir::ids::SurfaceId::mint(format!("creo:visibgeom:surface#{surface_id}"))
                    .unwrap();
            scan.surfaces.row_owners.push(SurfaceRowOwner {
                surface_id,
                owner: SurfaceOwner::Body(0x00f5_8170),
                offset: index,
            });
        }
        let body = ir.geometry.bodies.first().unwrap().id.clone();
        let mut notes = Notes::default();
        crate::decode::with_service_context(|ctx| {
            let rows = crate::attributes::attributes(ctx, section(&scan, "NeuPrtSld").unwrap())?;
            transfer(ctx, &scan, &mut ir, &mut notes, Some(&rows))
        })
        .unwrap();
        assert_eq!(ir.model.mass_properties.len(), usize::from(identified));
        if let Some(record) = ir.model.mass_properties.first() {
            assert_eq!(
                record.target,
                InstanceTarget::new(PhysicsTarget::Body { body })
            );
            assert_eq!(
                record.material,
                ir.model
                    .physical_materials
                    .first()
                    .map(|material| material.id.clone())
            );
        }
        assert_eq!(
            notes
                .into_losses()
                .any(|note| note.code == CreoLossCode::MetadataUnread.kind()),
            !identified
        );
    }
}

#[test]
fn a_mass_record_states_a_result_by_its_revision_or_a_measure_that_is_not_zero() {
    for (name, token, expected) in [
        (&b"revnum"[..], Token::Integer(None), false),
        (b"revnum", Token::Integer(Some(3)), true),
        (b"vrevnum", Token::Integer(Some(3)), true),
        (b"value", Token::Real(Some(0.0)), false),
        (b"value", Token::Real(Some(1.5)), true),
        (b"volume", Token::Real(None), true),
        (b"eps", Token::Real(Some(0.01)), false),
        (b"density", Token::Real(Some(2.0)), false),
    ] {
        assert_eq!(states_result(name, token), expected, "{name:?} {token:?}");
    }
}

fn legacy_basic_text_scan(body: &str) -> crate::container::ContainerScan<'static> {
    let bytes = format!("#UGC:1\nNULL\n#P_OBJECT 1\n{body}#END_OF_P_OBJECT\n#Pro/ENGINEER 2001\n")
        .into_bytes();
    crate::container::scan_bytes_ok(bytes)
}

#[test]
fn legacy_basic_text_reads_two_and_three_entry_unit_arrays() {
    use cadmpeg_ir::design::units::UnitSymbol;
    let two_units = concat!(
        "@Sld_BasicText 1 0\n0 1 ->\n",
        "@mass_prop_ptr 2 0\n1 2 ->\n",
        "@vrevnum 3 1\n2 3 -1\n",
        "@volume 4 2\n2 4 0\n",
        "@mat_name_ptr 5 10\n1 5 NULL\n",
        "@unit_arr 6 0\n1 6 [2]\n2 6 \n",
        "@name 7 10\n3 7 MM\n",
        "@unit_type 8 1\n3 8 0\n",
        "2 6 \n3 7 GRAM\n3 8 1\n",
    );
    let scan = legacy_basic_text_scan(two_units);
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut notes = Notes::default();
    crate::decode::with_service_context(|ctx| transfer(ctx, &scan, &mut ir, &mut notes, None))
        .unwrap();
    let units = ir
        .model
        .product_definitions
        .first()
        .and_then(|def| def.units.as_ref())
        .expect("units");
    assert_eq!(units.length, UnitSymbol::Mm);
    assert_eq!(units.mass, Some(UnitSymbol::G));
    assert_eq!(units.time, None);
    assert_eq!(notes.into_losses().count(), 0);

    let three_units_hours = concat!(
        "@Sld_BasicText 1 0\n0 1 ->\n",
        "@assem_mass_prop_ptr 2 0\n1 2 ->\n",
        "@vrevnum 3 1\n2 3 42\n",
        "@volume 4 2\n2 4 0\n",
        "@unit_arr 5 0\n1 5 [3]\n2 5 \n",
        "@name 6 10\n3 6 MM\n",
        "@unit_type 7 1\n3 7 0\n",
        "2 5 \n3 6 POUND\n3 7 1\n",
        "2 5 \n3 6 HOURS\n3 7 2\n",
        "@p_unit_info 8 0\n1 8 ->\n",
    );
    let scan = legacy_basic_text_scan(three_units_hours);
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut notes = Notes::default();
    crate::decode::with_service_context(|ctx| transfer(ctx, &scan, &mut ir, &mut notes, None))
        .unwrap();
    let units = ir
        .model
        .product_definitions
        .first()
        .and_then(|def| def.units.as_ref())
        .expect("units");
    assert_eq!(units.length, UnitSymbol::Mm);
    assert_eq!(units.mass, Some(UnitSymbol::Lb));
    assert_eq!(units.time, Some(UnitSymbol::H));
    let losses: Vec<_> = notes.into_losses().collect();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, CreoLossCode::MetadataUnread.kind());
}

#[test]
fn legacy_basic_text_rejects_missing_time_when_p_unit_info_is_present() {
    let missing_time = concat!(
        "@Sld_BasicText 1 0\n0 1 ->\n",
        "@unit_arr 2 0\n1 2 [2]\n2 2 \n",
        "@name 3 10\n3 3 MM\n",
        "@unit_type 4 1\n3 4 0\n",
        "2 2 \n3 3 GRAM\n3 4 1\n",
        "@p_unit_info 5 0\n1 5 ->\n",
    );
    let scan = legacy_basic_text_scan(missing_time);
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut notes = Notes::default();
    crate::decode::with_service_context(|ctx| transfer(ctx, &scan, &mut ir, &mut notes, None))
        .unwrap();
    let losses: Vec<_> = notes.into_losses().collect();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, CreoLossCode::MetadataUnread.kind());
}
