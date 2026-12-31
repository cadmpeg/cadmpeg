// SPDX-License-Identifier: Apache-2.0
//! Unit tests for projecting `massprops` segments into mass properties.

use super::run_annotations;
use crate::loss::EdrawingsLossCode;
use crate::test_support::hsf::Stream;
use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::declared_measures::{DeclaredQuantity, MeasureBasis};
use cadmpeg_ir::document::CadIr;

#[test]
fn converts_massprops_si_units_and_records_extra_config_loss() {
    let mut s = Stream::new();
    let mut opt =
        b"mass=2.5,volume=0.001,area=0.06,grav_center_x=0.1,grav_center_y=-0.2,grav_center_z=0.3,\
         lx_x=1,lx_y=0,lx_z=0,px=0.002,ly_x=0,ly_y=1,ly_z=0,py=0.003,lz_x=0,lz_y=0,lz_z=1,pz=0.004,\
         material=\"Alloy\xe9\""
            .to_vec();
    s.header(2).open("config0").open("massprops");
    s.raw(b"U");
    s.raw(&u16::try_from(opt.len()).expect("len").to_le_bytes());
    s.raw(&std::mem::take(&mut opt));
    s.close()
        .close()
        .open("config1")
        .open("massprops")
        .user_option("mass=1.0,volume=0.001,area=0.06")
        .close()
        .close()
        .trailer_and_end();

    let (ir, losses) = run_annotations(s, true);
    assert!(validate_neutral(&ir).unwrap().is_ok());
    assert_eq!(ir.model.mass_properties.len(), 1);
    let mp = &ir.model.mass_properties[0];
    assert_eq!(
        mp.mass.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(2.5)
    );
    assert!(mp.density.is_none());
    let com = mp.center_of_mass.expect("center_of_mass").get();
    assert!((com.x - 100.0).abs() < 1e-9);
    assert!((com.y + 200.0).abs() < 1e-9);
    assert!((com.z - 300.0).abs() < 1e-9);
    let inertia = mp.inertia.as_ref().expect("inertia");
    assert!((inertia.moments[0].get() - 2000.0).abs() < 1e-9);
    assert!(inertia
        .axes
        .as_ref()
        .is_some_and(cadmpeg_ir::transform::Transform::is_proper_rigid));
    assert_eq!(ir.model.physical_materials.len(), 1);
    assert_eq!(
        ir.model.physical_materials[0].name.as_deref(),
        Some("Alloy\u{00e9}")
    );
    assert_eq!(ir.model.declared_measures.len(), 3);
    assert!(ir
        .model
        .declared_measures
        .iter()
        .all(|m| m.basis == Some(MeasureBasis::Cache)));
    assert!(ir.model.declared_measures.iter().any(|m| matches!(
        m.quantity,
        DeclaredQuantity::Volume { value } if (value.get() - 1.0e6).abs() < 1e-3
    )));
    assert!(ir.model.declared_measures.iter().any(|m| matches!(
        m.quantity,
        DeclaredQuantity::SolidArea { value } if (value.get() - 6.0e4).abs() < 1e-3
    )));
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::PropertyEncodingAssumed.kind()));
    assert!(losses
        .iter()
        .any(|l| l.code == EdrawingsLossCode::MassPropertiesConfigDropped.kind()));
}

fn massprops(options: &str) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut s = Stream::new();
    s.header(2)
        .open("config0")
        .open("massprops")
        .user_option(options)
        .close()
        .close()
        .trailer_and_end();
    run_annotations(s, true)
}

#[test]
fn turned_principal_axes_turn_the_local_axes_onto_the_stated_vectors() {
    let (ir, _) = massprops(
        "lx_x=0.8660254037844387,lx_y=0.5,lx_z=0,ly_x=-0.5,ly_y=0.8660254037844387,ly_z=0,\
         lz_x=0,lz_y=0,lz_z=1,px=1,py=2,pz=3",
    );
    let axes = ir.model.mass_properties[0]
        .inertia
        .as_ref()
        .and_then(|inertia| inertia.axes)
        .expect("axes");
    let x = axes
        .apply_vector(cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0))
        .expect("finite")
        .get();
    assert!(
        (x.x - 0.866_025_403_784_438_7).abs() < 1e-12 && (x.y - 0.5).abs() < 1e-12,
        "{x:?}"
    );
}

#[test]
fn a_mass_property_value_past_the_range_of_the_document_is_reported() {
    for options in [
        "mass=1,grav_center_x=1e307,grav_center_y=0,grav_center_z=0",
        "mass=1,px=1e307,py=1,pz=1",
        "mass=1,volume=1e307",
    ] {
        let (_, losses) = massprops(options);
        assert!(
            losses
                .iter()
                .any(|loss| loss.code == EdrawingsLossCode::PropertyNotTransferred.kind()),
            "{options}: {losses:?}"
        );
    }
}
