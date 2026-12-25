// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic Inventor byte-fixture builders and diagnostic readers for
//! crate tests.

pub(crate) mod base_envelope;
pub(crate) mod coil;
pub(crate) mod combine;
pub(crate) mod history_carrier;
pub(crate) mod records;
pub(crate) mod reference_list;
pub(crate) mod rse_compression;
pub(crate) mod selector;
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

/// The feature records of `document`.
pub(crate) fn features(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    document: &crate::rse::RseInventory<'_>,
) -> Result<crate::feature::FeatureInventory, cadmpeg_core::CodecError> {
    let framing = std::cell::OnceCell::new();
    let history = crate::feature::history_states::History::new(&document.active_carrier, &framing);
    crate::feature::inventory(ctx, document, &history)
}

/// The findings of the native validation of `ir`, in a context over `input`.
pub(crate) fn native_findings(
    input: &[u8],
    ir: &cadmpeg_ir::CadIr,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::codec::Codec;

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(input, &arena, &DecodePolicy::service())
        .expect("validation context");
    crate::InventorCodec
        .validate_native(&ctx, ir, None)
        .expect("native validation")
}

/// A sketch without loops on the plane through the origin with the axes
/// `normal` and `u_axis`.
pub(crate) fn origin_plane_sketch(
    id: cadmpeg_ir::design::ids::SketchId,
    owner: &str,
    normal: cadmpeg_ir::math::Vector3,
    u_axis: cadmpeg_ir::math::Vector3,
) -> crate::sketch::read::ReadSketch {
    use crate::sketch::read::{ReadSketch, SketchAxes};

    let axes = SketchAxes::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0), normal, u_axis)
        .expect("sketch plane");
    ReadSketch {
        id,
        owner: cadmpeg_ir::design::ids::FeatureId::mint(owner).expect("sketch owner"),
        name: None,
        frame: cadmpeg_ir::design::construction::FrameValue::from_normal_and_u_axis(
            axes.origin,
            axes.normal,
            axes.u_axis,
        ),
        axes,
        profiles: Vec::new(),
        native_ref: None,
    }
}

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

/// A placed, unsuppressed history node of the feature `key`.
pub(crate) fn design_node(key: &str, ordinal: u64) -> crate::feature::node::Node {
    use crate::feature::node::{Node, NodeKind};

    Node {
        id: cadmpeg_ir::design::ids::FeatureId::mint(format!("inventor:design:feature#{key}"))
            .expect("feature id"),
        record: format!("inventor:pmdc:feature#{key}"),
        ordinal,
        name: Some(key.to_owned()),
        suppressed: Some(false),
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Feature("InventorFeature".into()),
    }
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

/// The root assembly with two placed occurrences of one embedded part, holding
/// the native record `record_id`.
pub(crate) fn assembly_ir(record_id: &str) -> cadmpeg_ir::CadIr {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::transform::Transform;

    let mut ir = root_part_ir();
    hold_native_record(&mut ir, record_id);
    ir.model.product_definitions[0].kind = Some(ProductDefinitionKind::Assembly);
    let prototype =
        ProductDefinitionId::mint("inventor:product:definition#part").expect("prototype");
    ir.model
        .product_definitions
        .push(ProductDefinition::new(prototype.clone(), Storage::Embedded));
    for id in [1u32, 2] {
        let occurrence = OccurrenceId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
            id,
        );
        ir.model.product_definitions[0]
            .occurrences
            .push(occurrence.clone());
        ir.model.occurrences.push(Occurrence::new(
            occurrence,
            prototype.clone(),
            Some(Transform::identity()),
        ));
    }
    ir
}

/// The record `value` of the type `type_id` at `ordinal` in the segment
/// `segment`.
pub(crate) fn located<T>(
    value: T,
    type_id: [u8; 16],
    ordinal: u32,
) -> crate::record_identity::Located<T> {
    crate::record_identity::Located::new(
        value,
        crate::record_identity::RecordTypeId::from_bytes(type_id),
        cadmpeg_ir::identity_key!("segment"),
        ordinal,
    )
}

/// Resolves a reference to the property of `properties` at its record ordinal.
pub(crate) fn property_by_reference<'a>(
    properties: &'a [crate::feature::PmDcFeatureProperty],
) -> impl Fn(crate::pmdc::PmDcReference) -> Option<&'a crate::feature::PmDcFeatureProperty> {
    move |reference| {
        properties
            .iter()
            .find(|property| Some(property.identity.record_ordinal) == reference.record_ordinal())
    }
}

/// A read sketch entity outside construction geometry, with no native record.
pub(crate) fn read_entity(
    id: String,
    sketch: cadmpeg_ir::design::ids::SketchId,
    curve: crate::sketch::read::ReadCurve,
) -> crate::sketch::read::ReadEntity {
    crate::sketch::read::ReadEntity {
        id: cadmpeg_ir::design::ids::SketchEntityId::mint(id).expect("entity id"),
        sketch,
        curve,
        construction: false,
        native_ref: None,
        endpoint_refs: Vec::new(),
    }
}

/// A service-policy context over no input that lives for the whole test.
pub(crate) fn context() -> cadmpeg_core::decode::DecodeContext<'static> {
    // The arena outlives every test context.
    let arena: &'static cadmpeg_core::decode::DecodeArena =
        Box::leak(Box::new(cadmpeg_core::decode::DecodeArena::new()));
    cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("context")
    .0
}

/// The formula that `neutral` states over `references`. Its text names each
/// parameter by the key of its id.
pub(crate) fn formula(
    neutral: &str,
    references: &[&cadmpeg_ir::design::ids::ParameterId],
) -> crate::design::Formula {
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    let refs = references
        .iter()
        .map(|id| ParameterRef {
            target: RefTarget::Parameter((*id).clone()),
            through: None,
        })
        .collect::<Vec<_>>();
    let mut text = neutral.to_owned();
    let mut placed = Vec::new();
    for (index, id) in references.iter().enumerate() {
        let mark = format!("${index}");
        let name = id.as_str().rsplit('#').next().expect("key");
        let start = text.find(&mark).expect("reference mark");
        text.replace_range(start..start + mark.len(), name);
        placed.push((start..start + name.len(), (*id).clone()));
    }
    crate::design::Formula {
        text,
        references: placed,
        tree: cadmpeg_ir::design::expr::parse(neutral, &refs, &[]).ok(),
    }
}
