// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic Inventor byte-fixture builders and diagnostic readers for
//! crate tests.

pub(crate) mod base_envelope;
pub(crate) mod coil;
pub(crate) mod combine;
pub(crate) mod history_carrier;
pub(crate) mod records;
pub(crate) mod rse_compression;
pub(crate) mod test_fixtures;
pub(crate) mod truncation;

pub(crate) mod sheet_metal;

pub(crate) mod mirror;
pub(crate) mod rectangular_pattern;

pub(crate) mod surface_extrusion;

pub(crate) mod sketch_curves;
pub(crate) mod sketch_relations;
pub(crate) mod split;
pub(crate) mod thicken;

pub(crate) mod thread;

/// Adds an empty native record with the id `id`.
pub(crate) fn hold_native_record(ir: &mut cadmpeg_ir::CadIr, id: &str) {
    let id = cadmpeg_ir::ids::Identity::new(id).expect("native id");
    let record = cadmpeg_ir::native::NativeRecord::new(id, serde_json::Map::new());
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![record.expect("native record")],
        );
}

pub(crate) fn root_part_ir() -> cadmpeg_ir::CadIr {
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, ProductDefinitionKind};

    let id = ProductDefinitionId::mint("inventor:document:product#root").expect("root part id");
    let mut definition = ProductDefinition::root(id, ExternalDocument::default());
    definition.kind = Some(ProductDefinitionKind::Part);
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.model.product_definitions.push(definition);
    ir.source = Some(cadmpeg_ir::SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(cadmpeg_core::dialect::DialectMatch::admitted(
            cadmpeg_core::dialect_id!("inventor:cfb3-rse31-meta8"),
        )),
        [(
            cadmpeg_core::nonblank_literal!("document_kind"),
            "part".to_owned(),
        )]
        .into_iter()
        .collect(),
    ));
    ir
}
