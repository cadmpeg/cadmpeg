// SPDX-License-Identifier: Apache-2.0
//! Parts that a product's shape states only as triangles.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::loss::StepLossCode;
use crate::StepCodec;

/// A tetrahedron stated only as a triangulated surface set, the product
/// structure of one part, and the shape representation `shape` that the
/// part's `SHAPE_DEFINITION_REPRESENTATION` names, with `extra` records.
fn tetrahedron_part(shape: u32, extra: &str) -> String {
    format!(
        "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('tessellated part'),'2;1');
FILE_NAME('part','2026-11-16T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));
ENDSEC;
DATA;
#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));
#11=COORDINATES_LIST('corners',4,((0.,0.,0.),(10.,0.,0.),(0.,10.,0.),(0.,0.,10.)));
#12=TRIANGULATED_SURFACE_SET('tetrahedron',#11,4,(),(),((1,3,2),(1,2,4),(2,3,4),(3,1,4)));
#13=TESSELLATED_SHAPE_REPRESENTATION('mesh',(#12),#2);
#20=APPLICATION_CONTEXT('managed model based 3d engineering');
#21=PRODUCT_CONTEXT('',#20,'mechanical');
#22=PRODUCT('tetrahedron','tetrahedron','',(#21));
#23=PRODUCT_DEFINITION_FORMATION('','',#22);
#24=PRODUCT_DEFINITION_CONTEXT('part definition',#20,'design');
#25=PRODUCT_DEFINITION('design','',#23,#24);
#26=PRODUCT_DEFINITION_SHAPE('','',#25);
#27=SHAPE_DEFINITION_REPRESENTATION(#26,#{shape});
{extra}ENDSEC;
END-ISO-10303-21;
"
    )
}

/// The part's one product definition owns the mesh, the mesh represents no
/// body, and the model validates.
fn assert_owned_mesh(source: &str) {
    let decoded = StepCodec::default()
        .decode(
            &mut Cursor::new(source.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("the tessellated part decodes");
    let ir = decoded.ir();
    assert!(ir.geometry.bodies.is_empty());
    assert_eq!(ir.model.tessellations.len(), 1);
    let mesh = &ir.model.tessellations[0];
    assert_eq!(mesh.of.body().cloned(), None);
    assert_eq!(ir.model.product_definitions.len(), 1);
    let definition = &ir.model.product_definitions[0];
    assert!(definition.bodies.is_empty());
    assert_eq!(
        mesh.of,
        cadmpeg_ir::tessellation::Meshed::definition(definition.id.clone())
    );
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::TessellationItemUndeclared.kind()));
    let validation = cadmpeg_ir::validate_neutral(ir, decoded.report().losses.clone())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn a_part_shape_that_lists_a_mesh_owns_it() {
    assert_owned_mesh(&tetrahedron_part(13, ""));
}

#[test]
fn a_mesh_related_to_a_part_shape_belongs_to_the_part() {
    let extra = "#30=CARTESIAN_POINT('origin',(0.,0.,0.));
#31=DIRECTION('z',(0.,0.,1.));
#32=DIRECTION('x',(1.,0.,0.));
#33=AXIS2_PLACEMENT_3D('',#30,#31,#32);
#34=SHAPE_REPRESENTATION('part',(#33),#2);
#35=SHAPE_REPRESENTATION_RELATIONSHIP('','',#34,#13);
";
    assert_owned_mesh(&tetrahedron_part(34, extra));
}

#[test]
fn writer_places_one_mesh_in_its_product_for_two_occurrences() {
    use crate::export::write_step;
    use crate::{StepSchema, StepWriteOptions};
    use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
    use cadmpeg_ir::transform::Transform;

    let source = tetrahedron_part(13, "");
    let decoded = StepCodec::default()
        .decode(
            &mut Cursor::new(source.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode part");
    let mut ir = decoded.ir().clone();
    let part = ir.model.product_definitions[0].id.clone();
    ir.model.product_definitions[0].storage = Storage::Embedded;
    let mut assembly = ProductDefinition::new(
        "test:assembly:product-definition#assembly"
            .try_into()
            .expect("id"),
        Storage::File {
            document: ExternalDocument::default(),
            source: None,
        },
    );
    for (name, x) in [("first", 10.0), ("second", 20.0)] {
        let id: cadmpeg_ir::ids::OccurrenceId = format!("test:assembly:occurrence#{name}")
            .try_into()
            .expect("id");
        let transform = Transform::affine([
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("transform");
        assembly.occurrences.push(id.clone());
        ir.model
            .occurrences
            .push(Occurrence::new(id, part.clone(), Some(transform)));
    }
    ir.model.product_definitions.push(assembly);
    let mut bytes = Vec::new();
    let report = write_step(
        &ir,
        &mut bytes,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write");
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::TessellationDisplayOmitted.kind()));
    let written = StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode written file");
    let model = &written.ir().model;
    assert_eq!(model.tessellations.len(), 1);
    let cadmpeg_ir::tessellation::Meshed::Definition { definition, .. } =
        &model.tessellations[0].of
    else {
        panic!("mesh body")
    };
    let occurrences: Vec<_> = model
        .occurrences
        .iter()
        .filter(|occurrence| &occurrence.prototype == definition)
        .collect();
    assert_eq!(occurrences.len(), 2);
    let mut translations: Vec<_> = occurrences
        .iter()
        .map(|occurrence| occurrence.transform.expect("placement").rows()[0][3])
        .collect();
    translations.sort_by(f64::total_cmp);
    assert_eq!(translations, [10.0, 20.0]);
}

#[test]
fn writer_reports_display_and_unresolved_mesh_roles() {
    use crate::export::write_step;
    use crate::{StepSchema, StepWriteOptions};
    use cadmpeg_ir::tessellation::Meshed;

    let source = tetrahedron_part(13, "");
    let decoded = StepCodec::default()
        .decode(
            &mut Cursor::new(source.as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode part");
    let mut ir = decoded.ir().clone();
    let definition = ir.model.product_definitions[0].id.clone();
    let id = ir.model.tessellations[0].id.to_string();
    for (role, unresolved) in [
        (
            Meshed::Display {
                definition: definition.clone(),
            },
            false,
        ),
        (
            Meshed::Pmi {
                pmi: "cadir:model:pmi#marker".try_into().expect("id"),
            },
            false,
        ),
        (Meshed::Unresolved, true),
    ] {
        ir.model.tessellations[0].of = role;
        let mut bytes = Vec::new();
        let report = write_step(
            &ir,
            &mut bytes,
            StepSchema::Ap242Edition3,
            &StepWriteOptions::default(),
        )
        .expect("write");
        let code = if unresolved {
            StepLossCode::TessellationRoleUnresolved
        } else {
            StepLossCode::TessellationDisplayOmitted
        };
        assert!(report
            .losses
            .iter()
            .any(|loss| loss.code == code.kind() && loss.message.contains(&id)));
        let written = StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode");
        assert_eq!(
            written.ir().model.tessellations.len(),
            usize::from(unresolved)
        );
        if unresolved {
            assert_eq!(
                written.ir().model.tessellations[0].vertices(),
                ir.model.tessellations[0].vertices()
            );
        }
    }
}

#[test]
fn writer_carries_mesh_body_name_color_and_visibility() {
    use crate::export::write_step;
    use crate::{StepSchema, StepWriteOptions};
    use cadmpeg_ir::tessellation::Meshed;

    let decoded = StepCodec::default()
        .decode(
            &mut Cursor::new(tetrahedron_part(13, "").as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode");
    let mut ir = decoded.ir().clone();
    let definition = ir.model.product_definitions[0].id.clone();
    ir.model.tessellations[0].of = Meshed::Definition {
        definition,
        name: cadmpeg_core::text::NonBlankString::new("Part mesh".to_owned()),
        color: Some(cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0).expect("color")),
        visible: Some(false),
    };
    let mut bytes = Vec::new();
    write_step(
        &ir,
        &mut bytes,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write");
    let written = StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode written file");
    assert_eq!(written.ir().model.tessellations.len(), 1);
    assert!(matches!(
        written.ir().model.tessellations[0].of,
        Meshed::Definition {
            visible: Some(false),
            ..
        }
    ));
}

#[test]
fn writer_preserves_product_display_mesh_with_exact_body() {
    use crate::export::write_step;
    use crate::{StepSchema, StepWriteOptions};
    use cadmpeg_ir::tessellation::Meshed;

    let decoded = StepCodec::default()
        .decode(
            &mut Cursor::new(tetrahedron_part(13, "").as_bytes()),
            &DecodeOptions::default(),
        )
        .expect("decode mesh");
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("cube");
    ir.model.product_definitions[0].label = Some("cube".into());
    let definition = ir.model.product_definitions[0].id.clone();
    let mut mesh = decoded.ir().model.tessellations[0].clone();
    mesh.of = Meshed::Display { definition };
    ir.model.tessellations.push(mesh);
    let mut bytes = Vec::new();
    let report = write_step(
        &ir,
        &mut bytes,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write");
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::TessellationDisplayOmitted.kind()));
    let written = StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode");
    let [mesh] = written.ir().model.tessellations.as_slice() else {
        panic!("one display mesh")
    };
    let Meshed::Display { definition } = &mesh.of else {
        panic!("display mesh")
    };
    let product = written
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|product| &product.id == definition)
        .expect("owning product");
    assert_eq!(product.bodies.len(), 1);
}
