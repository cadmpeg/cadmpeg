// SPDX-License-Identifier: Apache-2.0
//! Texts cut to their field's width, and material records the writer skips.

use std::io::Cursor;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::topology::Color;
use cadmpeg_test_support::appearance::{bind_color, in_one_instance};

use crate::SldprtCodec;

#[test]
fn every_capacity_field_fits_its_u8_count() {
    for field in crate::writer::CAPACITY_FIELDS {
        let stored = if field.field == "unit name" {
            field.width * 2
        } else {
            field.width
        };
        assert!(u8::try_from(stored).is_ok(), "{field:?}");
    }
}

fn source_less_cube() -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.geometry
        .faces
        .iter_mut()
        .for_each(|face| face.name = None);
    ir.geometry
        .edges
        .iter_mut()
        .for_each(|edge| edge.set_param_range(None));
    ir
}

fn steel() -> Color {
    Color::new(32.0 / 255.0, 64.0 / 255.0, 128.0 / 255.0, 1.0).unwrap()
}

#[test]
fn an_overlong_material_name_is_cut_before_a_surrogate_pair() {
    let mut ir = source_less_cube();
    // 254 units, then a pair that would end at unit 256.
    let stem = "M".repeat(254);
    ir.geometry.bodies[0].name = Some(format!("{stem}\u{1f600}"));
    ir.geometry.bodies[0].color = Some(steel());
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let plan = SldprtCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    let cut = plan
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "value.unwritable")
        .unwrap();
    assert!(
        cut.message.contains(&format!(
            "{body} material name: 256 UTF-16 code units cut to 254; the field holds 255"
        )),
        "{}",
        cut.message
    );
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap();
    assert!(decoded
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.name.as_deref() == Some(stem.as_str())));
}

/// The part material is what the body shows: its own colour before a bound
/// appearance, and no appearance of one instance alone.
#[test]
fn the_part_material_is_the_colour_the_body_shows() {
    let mut ir = source_less_cube();
    let body = ir.geometry.bodies[0].id.clone();
    let target = AppearanceTarget::Body(body.clone());
    let red = Color::new(1.0, 0.0, 0.0, 1.0);
    ir.geometry.bodies[0].color = None;
    bind_color(&mut ir, in_one_instance(target.clone()), "Instance", red);
    bind_color(&mut ir, target, "Steel", Some(steel()));
    let names = |ir: &cadmpeg_ir::CadIr| {
        let materials = crate::writer::materials::swobjects_materials(ir);
        let written = materials.records.iter().map(|record| record.source);
        let skipped = materials.skipped.iter().map(|(source, _)| *source);
        (
            written.map(str::to_owned).collect::<Vec<_>>(),
            skipped.map(str::to_owned).collect::<Vec<_>>(),
        )
    };
    let (instance, bound) = (
        "test:model:appearance#Instance".to_owned(),
        "test:model:appearance#Steel".to_owned(),
    );
    assert_eq!(names(&ir), (vec![bound.clone()], vec![instance.clone()]));
    ir.geometry.bodies[0].color = red;
    assert_eq!(
        names(&ir),
        (vec![body.as_str().to_owned()], vec![instance, bound])
    );
}

#[test]
fn an_overlong_generated_unit_name_is_cut() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let id = "sldprt:metadata:source_linear_unit_name#0:0";
    ir.model
        .attributes
        .push(cadmpeg_ir::attributes::SourceAttribute {
            id: cadmpeg_ir::ids::AttributeId::mint(id).unwrap(),
            target: cadmpeg_ir::attributes::AttributeTarget::Document.into(),
            name: "source_linear_unit_name".into(),
            values: vec![Some(cadmpeg_ir::attributes::AttributeValue::String(
                "u".repeat(130),
            ))],
        });
    let mut cut = Vec::new();
    let (objects, _) = crate::writer::metadata_payloads(
        &ir,
        0.001,
        false,
        &mut crate::writer::UnwrittenAttributes::default(),
        &mut cut,
    );
    assert_eq!(
        cut,
        [format!(
            "{id} unit name: 130 UTF-16 code units cut to 127; the field holds 127"
        )]
    );
    let marker = objects
        .windows(b"moLengthUserUnits_c".len())
        .position(|window| window == b"moLengthUserUnits_c")
        .unwrap()
        + b"moLengthUserUnits_c".len();
    assert_eq!(objects[marker + 3], 254);
}
