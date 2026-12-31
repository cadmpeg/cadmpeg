// SPDX-License-Identifier: Apache-2.0

use super::{
    target::{Catalog, DialectFree, ResolvedWrite, TargetRequest},
    ArenaCoverage, ArenaDisposition, ArenaDispositions, CadirEncoder, Consumption, EditSupport,
    EncodeError, EncodeInput, Encoder, EncoderBackend, ExportBody, NativeDispositions,
    PatchConsumption, WritePath,
};
use crate::codec::write::test_support::CATALOG_WRITE_TARGETS;
use crate::examples::unit_cube;
use crate::ids::FormatId;
use crate::report::check::{Check, Finding, ValidationReport};
use crate::report::export::FidelityResolution;
use crate::report::strictness::{code_name, Strictness};
use crate::report::Severity;
use crate::schema::{EntityKind, EntitySchema};
use crate::source_fidelity::SourceFidelity;
use crate::test_support::wire;
use crate::CadIr;
use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
mod encode_sets;

mod dropped_records;
mod session;

#[test]
fn cadir_encoder_streams_the_canonical_json_shape() {
    let ir = unit_cube().expect("valid unit cube fixture");
    let mut encoded = Vec::new();
    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, None))
        .expect("empty-catalog inheritance resolves to CADIR identity");
    assert_eq!(
        wire::field_or_default::<Option<cadmpeg_core::dialect::DialectId>>(
            plan.report(),
            "identity/target"
        )
        .as_ref(),
        None
    );
    plan.write_to(&mut encoded).unwrap();
    let mut canonical = ir.to_canonical_json().unwrap();
    canonical.push('\n');
    assert_eq!(encoded, canonical.as_bytes());
}

#[test]
fn cadir_encoder_drops_a_record_past_the_document_bound() {
    const WITHIN: &str = "test:native:within#1";
    const PAST: &str = "test:native:past#1";
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let record = |id: &str, depth: usize| {
        let field = (0..depth).fold(serde_json::Value::Null, |inner, _| {
            serde_json::Value::Array(vec![inner])
        });
        crate::NativeRecord::new(
            crate::ids::Identity::new(id).unwrap(),
            [("field".to_owned(), field)].into_iter().collect(),
        )
        .unwrap()
    };
    let within = crate::bounds::MAX_DOCUMENT_DEPTH - 5;
    ir.native
        .namespace_any_mut(crate::design::names::CodecId::new("test").unwrap())
        .set_arena_records(
            "deep",
            vec![record(WITHIN, within), record(PAST, within + 1)],
        )
        .unwrap();
    let stub = crate::NativeUnknownRecord {
        links: vec![crate::ids::Identity::new(PAST).unwrap()],
        ..crate::NativeUnknownRecord::new(
            crate::ids::UnknownId::mint("test:source:part#holder").unwrap(),
        )
    };
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    ir.set_native_unknowns(&ctx, "test", std::slice::from_ref(&stub))
        .unwrap();

    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, None))
        .expect("a record past the bound does not refuse the write");
    let losses = |code: &str| {
        plan.report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == code)
            .collect::<Vec<_>>()
    };
    let omitted = losses("native.records-omitted");
    assert_eq!(omitted.len(), 1);
    assert_eq!(omitted[0].code.to_string(), "export/native.records-omitted");
    assert_eq!(omitted[0].severity, crate::report::Severity::Warning);
    assert_eq!(omitted[0].provenance, None);
    assert_eq!(omitted[0].count, Some(1));
    assert_eq!(omitted[0].entity, None);
    assert!(omitted[0].message.contains(PAST), "{}", omitted[0].message);
    assert!(losses("value.unwritable").is_empty());
    let mut encoded = Vec::new();
    plan.write_to(&mut encoded).unwrap();
    let written = CadIr::from_json(std::str::from_utf8(&encoded).unwrap()).unwrap();
    let kept = written
        .native
        .namespace_any("test")
        .unwrap()
        .arenas()
        .get("deep")
        .unwrap()
        .iter()
        .map(crate::NativeRecord::id)
        .collect::<Vec<_>>();
    assert_eq!(kept, [WITHIN]);
    let stubs = written.native_unknowns("test").unwrap();
    assert_eq!(stubs.len(), 1);
    assert!(stubs[0].links.is_empty());
    assert_eq!(written.geometry.faces.len(), ir.geometry.faces.len());
    assert_eq!(written.geometry.points.len(), ir.geometry.points.len());
}

/// A document whose scope excludes a class it holds records of writes
/// without those records. Where the scope excludes design, a model record's
/// reference into design is absent and an attribute whose target is a
/// design record is left out (§2.1). Each loss names what the write leaves
/// out, and the strict reader reads the output.
#[test]
fn cadir_encoder_drops_the_records_its_scope_excludes() {
    use crate::attributes::{AttributeTarget, AttributeValue, SourceAttribute};

    const PARAMETER: &str = "synthetic:test:parameter#depth";
    const NAMES_PARAMETER: &str = "synthetic:test:attribute#depth-value";
    const ON_CONFIGURATION: &str = "synthetic:test:attribute#large";
    const ON_DOCUMENT: &str = "synthetic:test:attribute#part-number";
    let attribute = |id: &str, entity: AttributeTarget, values| SourceAttribute {
        values,
        ..SourceAttribute::new(
            crate::ids::AttributeId::mint(id).unwrap(),
            entity.into(),
            "Part Number".into(),
        )
    };
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.design
        .parameters
        .push(crate::design::parameter::DesignParameter {
            kind: Some(crate::design::units::ValueKind::Text),
            ..crate::design::parameter::DesignParameter::new(
                crate::design::ids::ParameterId::mint(PARAMETER).unwrap(),
                crate::ids::ProductDefinitionId::mint("synthetic:test:product-definition#root")
                    .unwrap(),
                crate::design::parameter::ParameterDefinition::Driven,
            )
        });
    ir.model.attributes.extend([
        attribute(
            NAMES_PARAMETER,
            AttributeTarget::Document,
            vec![Some(AttributeValue::Parameter(
                crate::design::ids::ParameterId::mint(PARAMETER).unwrap(),
            ))],
        ),
        attribute(
            ON_CONFIGURATION,
            AttributeTarget::Configuration(
                crate::design::ids::ConfigurationId::mint("synthetic:test:configuration#large")
                    .unwrap(),
            ),
            Vec::new(),
        ),
        attribute(ON_DOCUMENT, AttributeTarget::Document, Vec::new()),
    ]);
    let mut value = json::to_value(&ir).unwrap();
    value["scope"] = cadmpeg_core::json!({"model": true, "design": false, "process": false});
    let (read, _, _) = CadIr::read(
        value.to_string().as_bytes(),
        &crate::read::ReadOptions::default(),
    )
    .expect("the read keeps the scope as written")
    .without_sidecar();

    let plan = CadirEncoder
        .plan(EncodeInput::new(&read, None))
        .expect("a scope breach does not refuse the write");
    let losses = |code: &str| {
        plan.report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == code)
            .collect::<Vec<_>>()
    };
    let omitted = losses("arena.omitted");
    assert_eq!(omitted.len(), 2);
    for (loss, id) in omitted.iter().zip([ON_CONFIGURATION, PARAMETER]) {
        assert_eq!(loss.code.to_string(), "export/arena.omitted");
        assert_eq!(loss.severity, crate::report::Severity::Warning);
        assert_eq!(loss.provenance, None);
        assert_eq!(loss.entity, None);
        assert!(loss.message.contains(id), "{}", loss.message);
    }
    let unwritable = losses("value.unwritable");
    let [unwritable] = unwritable.as_slice() else {
        panic!("one value.unwritable: {unwritable:?}");
    };
    assert_eq!(unwritable.code.to_string(), "export/value.unwritable");
    assert_eq!(unwritable.severity, crate::report::Severity::Warning);
    assert_eq!(unwritable.provenance, None);
    assert!(
        unwritable.message.contains(NAMES_PARAMETER),
        "{}",
        unwritable.message
    );
    let mut encoded = Vec::new();
    plan.write_to(&mut encoded).unwrap();
    let written = CadIr::from_json(std::str::from_utf8(&encoded).unwrap()).unwrap();
    assert_eq!(
        written.scope(),
        cadmpeg_core::decode::ContentScope::geometry()
    );
    assert!(written.design.parameters.is_empty());
    let attributes = written
        .model
        .attributes
        .iter()
        .map(|attribute| attribute.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(attributes, [NAMES_PARAMETER, ON_DOCUMENT]);
    assert_eq!(written.model.attributes[0].values, [None]);
    assert_eq!(written.geometry.faces.len(), ir.geometry.faces.len());
    assert_eq!(written.geometry.points.len(), ir.geometry.points.len());
}

#[test]
fn cadir_encoder_writes_a_repeated_id_once() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let equal = ir.geometry.points[0].clone();
    let original = ir.geometry.points[1].clone();
    let differing =
        crate::topology::Point::new(original.id.clone(), ir.geometry.points[2].position(), None);
    ir.geometry.points.extend([equal.clone(), differing]);

    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, None))
        .expect("a repeated id does not refuse the write");
    let invalid = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "record.invalid")
        .collect::<Vec<_>>();
    let [loss] = invalid.as_slice() else {
        panic!("one loss for the id whose copies differ: {invalid:?}");
    };
    assert!(
        loss.message.contains(original.id.as_str()) && !loss.message.contains(equal.id.as_str()),
        "{}",
        loss.message
    );
    let mut encoded = Vec::new();
    plan.write_to(&mut encoded).unwrap();
    let written = CadIr::from_json(std::str::from_utf8(&encoded).unwrap()).unwrap();
    assert_eq!(written.geometry.points.len(), ir.geometry.points.len() - 2);
    let kept = written
        .geometry
        .points
        .iter()
        .find(|point| point.id == original.id)
        .unwrap();
    assert_eq!(kept, &original);
}

const NEUTRAL_ENCODER: CoverageEncoder = CoverageEncoder(ArenaCoverage::Complete);

fn reported_lowering() -> crate::report::export::LoweringReport {
    use crate::report::export::{
        FeatureLowering, FeatureOperationKind, FreezeBoundary, LoweringOutcome, LoweringReport,
    };
    let trigger = crate::design::ids::FeatureId::mint("test:design:feature#boss").unwrap();
    LoweringReport {
        features: vec![FeatureLowering::new(
            trigger.clone(),
            FeatureOperationKind::Typed(crate::design::feature::OperationFamily::Extrude),
            LoweringOutcome::Frozen,
        )],
        freeze_boundaries: vec![FreezeBoundary {
            boundary_targets: vec![cadmpeg_core::text::NonBlankString::new("Boss").unwrap()],
            frozen_features: vec![crate::design::ids::FeatureId::mint(
                "test:design:feature#sketch",
            )
            .unwrap()],
            severed_parameters: vec![crate::design::ids::ParameterId::mint(
                "test:design:parameter#depth",
            )
            .unwrap()],
            severed_features: vec![crate::design::ids::FeatureId::mint(
                "test:design:feature#profile",
            )
            .unwrap()],
            live_downstream_features: vec![crate::design::ids::FeatureId::mint(
                "test:design:feature#hole",
            )
            .unwrap()],
            ..FreezeBoundary::new(trigger)
        }],
        ..LoweringReport::new()
    }
}

#[test]
fn a_dialect_free_encoder_refuses_an_explicit_target() {
    let ir = CadIr::empty();
    let error = NEUTRAL_ENCODER
        .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("any")))
        .unwrap_err();
    let EncodeError::UnsupportedTarget(refusal) = error else {
        panic!("a dialect-free encoder has no explicit targets")
    };
    assert_eq!(
        json::to_value(&refusal).expect("serialize refusal")["refusal"]["kind"],
        "unknown_explicit"
    );
    assert!(refusal.available().is_empty());
}

pub(super) struct CadirBackend<const PER_FILE: bool, F>(F);

pub(super) fn cadir_backend<const PER_FILE: bool, F>(f: F) -> CadirBackend<PER_FILE, F>
where
    F: Fn(&DecodeContext<'_>, EncodeInput<'_>) -> Result<ExportBody, CodecError>,
{
    CadirBackend(f)
}

impl<const PER_FILE: bool, F> EncoderBackend for CadirBackend<PER_FILE, F>
where
    F: Fn(&DecodeContext<'_>, EncodeInput<'_>) -> Result<ExportBody, CodecError>,
{
    const FORMAT: FormatId = crate::format_id!("cadir");
    const NAME: &'static str = "CADIR";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    const DEFINITION_PER_FILE: bool = PER_FILE;
    type Target = DialectFree;
    const TARGET: DialectFree = DialectFree;

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        _: crate::native::NativeToken,
        input: EncodeInput<'_>,
        (): (),
    ) -> Result<ExportBody, CodecError> {
        (self.0)(ctx, input)
    }
}

pub(super) fn synthesized_body(ir: &CadIr) -> ExportBody {
    ExportBody::synthesized(
        Vec::new(),
        ir,
        ArenaCoverage::Complete,
        NativeDispositions::written(),
    )
}

struct CatalogEncoder;

impl EncoderBackend for CatalogEncoder {
    const FORMAT: FormatId = crate::format_id!("test");
    const NAME: &'static str = "test";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Geometry);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    type Target = Catalog;
    const TARGET: Catalog = crate::write_catalog!(CATALOG_WRITE_TARGETS, Some(1));

    fn plan_resolved(
        &self,
        _: &DecodeContext<'_>,
        _token: crate::native::NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        let mut body = synthesized_body(input.ir);
        body.notes
            .push(format!("resolved {}", target.target_id().as_str()));
        body.write_path = WritePath::Synthesized {
            consumption: Consumption::Degraded {
                reason: "test backend never replays".to_owned(),
            },
        };
        Ok(body)
    }
}

#[test]
fn the_wrapper_stamps_the_resolved_target_on_a_catalog_plan() {
    let ir = CadIr::empty();
    let plan = CatalogEncoder
        .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("new")))
        .unwrap();
    assert_eq!(plan.report().format(), "test");
    assert_eq!(
        wire::field_or_default::<Option<cadmpeg_core::dialect::DialectId>>(
            plan.report(),
            "identity/target"
        )
        .as_ref(),
        Some(&cadmpeg_core::dialect_id!("test:new"))
    );
    assert_eq!(plan.report().notes, vec!["resolved test:new".to_owned()]);
}

/// A writer plans from a document that omits a product, and notes each
/// omitted name its demand reads or that it does not know (§2.1, §3.4).
#[test]
fn a_plan_notes_the_omitted_products_its_demand_reads() {
    let mut ir = CadIr::empty();
    ir.omitted_mut()
        .insert(cadmpeg_core::decode::Product::StoredStates);
    ir.omitted_mut()
        .insert(cadmpeg_core::decode::Omitted::Unknown(
            cadmpeg_core::text::NonBlankString::new("display_meshes").unwrap(),
        ));
    let omits = |notes: &[String]| -> Vec<String> {
        notes
            .iter()
            .filter(|note| note.starts_with("the document omits"))
            .cloned()
            .collect()
    };
    let design = NEUTRAL_ENCODER.plan(EncodeInput::new(&ir, None)).unwrap();
    assert_eq!(
        omits(&design.report().notes),
        [
            "the document omits display_meshes, stored_states; the cadir writer plans from what \
          it holds"
        ]
    );
    assert!(!design
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "product.omitted"));
    let geometry = CatalogEncoder.plan(EncodeInput::new(&ir, None)).unwrap();
    let losses = geometry
        .report()
        .losses
        .iter()
        .filter(|loss| code_name(&loss.code) == "export:product.omitted")
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].severity, Severity::Warning);
    assert!(losses[0].message.contains("stored_states"));
    assert_eq!(losses[0].count, None);
    assert_eq!(
        omits(&geometry.report().notes),
        ["the document omits display_meshes; the test writer plans from what it holds"]
    );
}

/// A displaced write is written and reported under a pinned strictness:
/// §3.2 gives the `target.*` codes no strict floor.
#[test]
fn a_pinned_strictness_writes_a_displaced_target() {
    let mut ir = CadIr::empty();
    ir.source = Some(
        json::from_value(cadmpeg_core::json!({
            "identity": {"kind": "unclassified", "format": "test"},
            "attributes": {},
        }))
        .unwrap(),
    );
    let pinned = Strictness {
        pinned: true,
        ..Strictness::default()
    };
    let plan = CatalogEncoder
        .plan(EncodeInput::new(&ir, None).with_strictness(&pinned))
        .expect("a pinned strictness writes a displaced target");
    let codes = plan
        .report()
        .losses
        .iter()
        .map(|loss| code_name(&loss.code))
        .filter(|code| code.starts_with("target."))
        .collect::<Vec<_>>();
    assert_eq!(codes, ["target.source-dialect-displaced"]);
}

fn recorded_at(depth: DecodeDepth) -> CadIr {
    let mut ir = CadIr::empty();
    ir.set_scope(depth.scope());
    ir
}

fn depth_notes(plan: &super::ExportPlan) -> Vec<&String> {
    plan.report()
        .notes
        .iter()
        .filter(|note| note.starts_with("the document records "))
        .collect()
}

#[test]
fn plan_never_refuses_on_scope_and_notes_a_shortfall() {
    for recorded in [DecodeDepth::Container, DecodeDepth::Geometry] {
        let ir = recorded_at(recorded);
        let plan = F3dCoverageEncoder(ArenaCoverage::Complete)
            .plan(EncodeInput::new(&ir, None))
            .unwrap();
        assert_eq!(
            depth_notes(&plan),
            [&format!(
                "the document records {recorded} depth; the f3d writer plans from design, so it \
                 wrote what the document holds"
            )]
        );
    }
    let full = recorded_at(DecodeDepth::Design);
    let plan = F3dCoverageEncoder(ArenaCoverage::Complete)
        .plan(EncodeInput::new(&full, None))
        .unwrap();
    assert!(depth_notes(&plan).is_empty());
}

#[test]
fn the_cadir_encoder_writes_the_depth_a_document_records() {
    assert_eq!(CadirEncoder.demand(), DecodeDemand::everything());
    for depth in [
        DecodeDepth::Container,
        DecodeDepth::Geometry,
        DecodeDepth::Design,
        DecodeDepth::Design,
    ] {
        let ir = recorded_at(depth);
        let plan = CadirEncoder.plan(EncodeInput::new(&ir, None)).unwrap();
        let mut encoded = Vec::new();
        plan.write_to(&mut encoded).unwrap();
        let written: serde_json::Value = json::from_slice(&encoded).unwrap();
        assert_eq!(written["scope"], json::to_value(depth.scope()).unwrap());
    }
}

#[test]
fn fidelity_resolution_follows_the_backend_consumption_when_provided() {
    let ir = CadIr::empty();
    let fidelity = SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(b"test source"));
    let plan = CatalogEncoder
        .plan(EncodeInput::new(&ir, Some(&fidelity)).with_target(TargetRequest::Explicit("new")))
        .unwrap();
    assert_eq!(
        wire::field::<crate::report::export::FidelityResolution>(
            plan.report().write_path(),
            "fidelity"
        ),
        FidelityResolution::Degraded {
            reason: "test backend never replays".to_owned()
        }
    );
}

macro_rules! uniform_dispositions {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        fn uniform_dispositions(disposition: ArenaDisposition) -> ArenaDispositions {
            ArenaDispositions {
                $($field: disposition,)*
                design: super::DesignArenaDispositions::uniform(disposition),
                process: super::ProcessArenaDispositions::uniform(disposition),
            }
        }
    };
}

crate::document::arena_registry!(uniform_dispositions);

struct CoverageEncoder(ArenaCoverage);

impl EncoderBackend for CoverageEncoder {
    const FORMAT: FormatId = crate::format_id!("cadir");
    const NAME: &'static str = "CADIR";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    type Target = DialectFree;
    const TARGET: DialectFree = DialectFree;

    fn plan_resolved(
        &self,
        _: &DecodeContext<'_>,
        _token: crate::native::NativeToken,
        input: EncodeInput<'_>,
        (): (),
    ) -> Result<ExportBody, CodecError> {
        Ok(ExportBody::synthesized(
            Vec::new(),
            input.ir,
            self.0,
            NativeDispositions::written(),
        ))
    }
}

fn coverage_losses(ir: &CadIr, coverage: ArenaCoverage) -> Vec<crate::report::loss::LossNote> {
    CoverageEncoder(coverage)
        .plan(EncodeInput::new(ir, None))
        .unwrap()
        .report()
        .losses
        .clone()
}

#[test]
fn an_omitted_design_sketch_arena_is_charged() {
    use crate::design::evaluation::EvaluationStatus;
    use crate::design::ops::sketch::{Sketch, SketchPlane, SketchSolve, SpatialSketch};

    let solve = || SketchSolve::new(EvaluationStatus::Current);
    let owner = crate::design::ids::FeatureId::mint("test:design:feature#1").unwrap();
    let mut ir = CadIr::empty();
    ir.design.sketches.push(Sketch::new(
        crate::design::ids::SketchId::mint("test:design:sketch#1").unwrap(),
        owner.clone(),
        SketchPlane::Block,
        solve(),
    ));
    ir.design.spatial_sketches.push(SpatialSketch::new(
        crate::design::ids::SpatialSketchId::mint("test:design:spatial-sketch#1").unwrap(),
        owner,
        solve(),
    ));
    let mut dispositions = uniform_dispositions(ArenaDisposition::Omitted);
    let losses = coverage_losses(&ir, ArenaCoverage::Declared(dispositions));
    assert_eq!(losses.len(), 2, "{losses:?}");
    for (loss, arena) in losses
        .iter()
        .zip(["design.sketches", "design.spatial_sketches"])
    {
        assert!(loss.message.contains(&format!("`{arena}`")), "{losses:?}");
        assert_eq!(
            loss.code.taxonomy(),
            crate::report::loss::LossTaxonomy::ParametricRecordOmitted
        );
    }
    dispositions.design.spatial_sketches = ArenaDisposition::Written;
    let losses = coverage_losses(&ir, ArenaCoverage::Declared(dispositions));
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].message.contains("`design.sketches`"),
        "{losses:?}"
    );
}

fn method_group(ordinal: u32) -> crate::process::groups::ProcessGroup {
    crate::process::groups::ProcessGroup::new(
        crate::design::ids::ProcessGroupId::try_from(format!("test:process:group#{ordinal}"))
            .unwrap(),
        crate::process::groups::GroupKind::Method,
    )
}

#[test]
fn an_omitted_process_arena_is_charged_as_a_process_record() {
    let mut ir = CadIr::empty();
    ir.process.groups.push(method_group(1));
    let mut dispositions = uniform_dispositions(ArenaDisposition::Written);
    dispositions.process.groups = ArenaDisposition::Omitted;
    let losses = coverage_losses(&ir, ArenaCoverage::Declared(dispositions));
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(losses[0].code.local_code(), "arena.omitted");
    assert_eq!(
        losses[0].code.taxonomy(),
        crate::report::loss::LossTaxonomy::ProcessRecordOmitted
    );
    assert!(losses[0].message.contains("`process.groups`"), "{losses:?}");
    assert!(coverage_losses(
        &ir,
        ArenaCoverage::Declared(uniform_dispositions(ArenaDisposition::Written))
    )
    .is_empty());
}

#[test]
fn the_wrapper_charges_one_loss_per_omitted_nonempty_arena() {
    let ir = unit_cube().expect("valid unit cube fixture");
    assert_eq!(ir.geometry.faces.len(), 6);
    assert!(ir.geometry.subds.is_empty());
    let mut dispositions = uniform_dispositions(ArenaDisposition::Written);
    dispositions.faces = ArenaDisposition::Omitted;
    dispositions.subds = ArenaDisposition::Omitted;

    let losses = coverage_losses(&ir, ArenaCoverage::Declared(dispositions));

    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(losses[0].code.namespace(), "export");
    assert_eq!(losses[0].code.local_code(), "arena.omitted");
    assert_eq!(
        losses[0].code.taxonomy(),
        crate::report::loss::LossTaxonomy::TopologyNotTransferred
    );
    assert!(
        losses[0].message.contains("`faces`"),
        "{}",
        losses[0].message
    );
    assert!(
        losses[0].message.contains("6 record(s)"),
        "{}",
        losses[0].message
    );
}

#[test]
fn a_dropped_edit_is_an_error_named_by_its_record_kind() {
    assert!(
        super::ListedExportLoss::EditDropped(EntityKind::SourceAttribute)
            .note("TEST", "keeps", Vec::<String>::new())
            .is_none()
    );
    let loss = super::ListedExportLoss::EditDropped(EntityKind::SourceAttribute)
        .note(
            "TEST",
            "keeps these records as stored",
            ["test:attribute#b", "test:attribute#a", "test:attribute#b"],
        )
        .unwrap();
    assert_eq!(loss.code.namespace(), "export");
    assert_eq!(loss.code.local_code(), "edit.dropped");
    assert_eq!(loss.severity, Severity::Error);
    assert_eq!(
        loss.code.taxonomy(),
        crate::report::loss::LossTaxonomy::AttributesNotTransferred
    );
    assert_eq!(
        loss.message,
        "the TEST write keeps these records as stored (2): test:attribute#a, test:attribute#b"
    );
}

#[test]
fn a_writer_reports_the_members_its_target_does_not_hold() {
    use cadmpeg_core::text::NonBlankString;

    use crate::design::feature::Driver;
    use crate::design::nested_override::RepresentationRef;
    use crate::design::refs::ConfigurationRef;
    use crate::products::{GeneratedFrom, Occurrence, Representation};
    use crate::test_support::design as fixture;

    let mut ir = fixture::document();
    let part = ir.model.product_definitions[0].id.clone();
    ir.model.product_definitions[0].generated_from = Some(GeneratedFrom {
        definition: Some(part.clone()),
        configuration: Some(ConfigurationRef::Named(
            NonBlankString::new("base").unwrap(),
        )),
        ..GeneratedFrom::new()
    });
    ir.model.product_definitions[0].active = Some(false);
    ir.model.product_definitions[0].representations = Some(vec![Representation::new(
        NonBlankString::new("simplified").unwrap(),
    )]);
    ir.design.features[0].driven_by = Some(Driver::Feature(fixture::id("feature", "fillet")));
    let occurrence: crate::ids::OccurrenceId = fixture::id("occurrence", "a");
    ir.model.occurrences.push({
        let mut occurrence = Occurrence::new(occurrence.clone(), part, None);
        occurrence.representation = Some(RepresentationRef::Named(
            NonBlankString::new("simplified").unwrap(),
        ));
        occurrence
    });

    let reasons = [
        "cannot store the representations of these product definitions",
        "cannot store the factory a table-driven member came from for these product definitions",
        "cannot store the deactivation of these product definitions",
        "cannot store the driving feature of these features",
        "cannot store which representation of their prototype these occurrences show",
    ];
    let f3d = F3dCoverageEncoder(ArenaCoverage::Complete)
        .plan(EncodeInput::new(&ir, None))
        .unwrap();
    let messages: Vec<_> = f3d
        .report()
        .losses
        .iter()
        .map(|loss| loss.message.as_str())
        .collect();
    for reason in reasons {
        assert!(
            messages.iter().any(|message| message.contains(reason)),
            "{reason} missing from {messages:?}"
        );
    }

    let cadir = CadirEncoder.plan(EncodeInput::new(&ir, None)).unwrap();
    let cadir_messages: Vec<_> = cadir
        .report()
        .losses
        .iter()
        .map(|loss| loss.message.as_str())
        .collect();
    for reason in reasons {
        assert!(
            cadir_messages
                .iter()
                .all(|message| !message.contains(reason)),
            "{reason} charged on CADIR: {cadir_messages:?}"
        );
    }
}

#[test]
fn listed_representations_lower_to_separate_definitions_and_charge_loss() {
    use cadmpeg_core::text::NonBlankString;

    use crate::design::nested_override::RepresentationRef;
    use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
    use crate::products::{
        ListedContent, Occurrence, ProductDefinition, Representation, RepresentationContent,
        Storage,
    };

    let mut ir = crate::examples::unit_cube().unwrap();
    let body_a = ir.geometry.bodies[0].id.clone();
    let mut body_b_val = ir.geometry.bodies[0].clone();
    let body_b = BodyId::mint("test:geometry:body#second").unwrap();
    body_b_val.id = body_b.clone();
    ir.geometry.bodies.push(body_b_val);

    let root_id = ProductDefinitionId::mint("test:model:product#root").unwrap();
    let studio_id = ProductDefinitionId::mint("test:model:product#studio").unwrap();
    let occ_a = OccurrenceId::mint("test:model:occurrence#a").unwrap();
    let occ_b = OccurrenceId::mint("test:model:occurrence#b").unwrap();

    let mut studio = ProductDefinition::new(studio_id.clone(), Storage::Embedded);
    studio.bodies = vec![body_a.clone(), body_b.clone()];
    studio.representations = Some(vec![
        Representation {
            content: Some(RepresentationContent::Listed(ListedContent {
                bodies: vec![body_a.clone()],
                ..ListedContent::new()
            })),
            ..Representation::new(NonBlankString::new("box").unwrap())
        },
        Representation {
            content: Some(RepresentationContent::Listed(ListedContent {
                bodies: vec![body_b.clone()],
                ..ListedContent::new()
            })),
            ..Representation::new(NonBlankString::new("cylinder").unwrap())
        },
    ]);

    let mut root = ProductDefinition::new(
        root_id,
        Storage::File {
            document: crate::provenance::ExternalDocument::default(),
            source: None,
        },
    );
    root.occurrences = vec![occ_a.clone(), occ_b.clone()];

    let mut first = Occurrence::new(occ_a.clone(), studio_id.clone(), None);
    first.representation = Some(RepresentationRef::Named(
        NonBlankString::new("box").unwrap(),
    ));
    let mut second = Occurrence::new(occ_b.clone(), studio_id.clone(), None);
    second.representation = Some(RepresentationRef::Named(
        NonBlankString::new("cylinder").unwrap(),
    ));

    ir.model.product_definitions = vec![root, studio];
    ir.model.occurrences = vec![first, second];

    let (lowered, split) = super::lower_listed_representations(&ir).expect("should lower");
    assert_eq!(split, vec![occ_a.clone(), occ_b.clone()]);
    assert!(
        !lowered
            .model
            .product_definitions
            .iter()
            .any(|def| def.id == studio_id),
        "unreferenced studio definition should be pruned"
    );
    let placed_a = lowered
        .model
        .occurrences
        .iter()
        .find(|occ| occ.id == occ_a)
        .unwrap();
    let placed_b = lowered
        .model
        .occurrences
        .iter()
        .find(|occ| occ.id == occ_b)
        .unwrap();
    assert_ne!(placed_a.prototype, placed_b.prototype);
    assert_eq!(placed_a.representation, None);
    assert_eq!(placed_b.representation, None);

    let def_a = lowered
        .model
        .product_definitions
        .iter()
        .find(|def| def.id == placed_a.prototype)
        .unwrap();
    let def_b = lowered
        .model
        .product_definitions
        .iter()
        .find(|def| def.id == placed_b.prototype)
        .unwrap();
    assert_eq!(def_a.bodies, vec![body_a]);
    assert_eq!(def_b.bodies, vec![body_b]);

    let plan = F3dCoverageEncoder(ArenaCoverage::Complete)
        .plan(EncodeInput::new(&ir, None))
        .unwrap();
    assert!(
        plan.report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("shared prototype")),
        "expected shared-prototype loss, got: {:?}",
        plan.report().losses
    );

    let cadir = CadirEncoder.plan(EncodeInput::new(&ir, None)).unwrap();
    assert!(
        !cadir
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("shared prototype")),
        "CADIR export must not lower listed representations"
    );
}

#[test]
fn lowering_listed_representation_prunes_unreferenced_prototype_bodies() {
    use cadmpeg_core::text::NonBlankString;

    use crate::design::nested_override::RepresentationRef;
    use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
    use crate::products::{
        ListedContent, Occurrence, ProductDefinition, Representation, RepresentationContent,
        Storage,
    };

    let mut ir = crate::examples::unit_cube().unwrap();
    let body_a = ir.geometry.bodies[0].id.clone();
    let mut body_b_val = ir.geometry.bodies[0].clone();
    let body_b = BodyId::mint("test:geometry:body#unlisted").unwrap();
    body_b_val.id = body_b.clone();
    ir.geometry.bodies.push(body_b_val);

    let root_id = ProductDefinitionId::mint("test:model:product#root").unwrap();
    let studio_id = ProductDefinitionId::mint("test:model:product#studio").unwrap();
    let occ_a = OccurrenceId::mint("test:model:occurrence#a").unwrap();

    let mut root = ProductDefinition::new(
        root_id,
        Storage::File {
            document: crate::provenance::ExternalDocument::default(),
            source: None,
        },
    );
    root.occurrences = vec![occ_a.clone()];

    let mut studio = ProductDefinition::new(studio_id.clone(), Storage::Embedded);
    studio.bodies = vec![body_a.clone(), body_b];
    studio.representations = Some(vec![Representation {
        content: Some(RepresentationContent::Listed(ListedContent {
            bodies: vec![body_a.clone()],
            ..ListedContent::new()
        })),
        ..Representation::new(NonBlankString::new("only_a").unwrap())
    }]);

    let mut occ = Occurrence::new(occ_a, studio_id, None);
    occ.representation = Some(RepresentationRef::Named(
        NonBlankString::new("only_a").unwrap(),
    ));

    ir.model.product_definitions = vec![root, studio];
    ir.model.occurrences = vec![occ];

    let (lowered, _) =
        super::lower_listed_representations(&ir).expect("expected listed rep lowering");
    let remaining: Vec<_> = lowered.geometry.bodies.iter().map(|b| &b.id).collect();
    assert_eq!(remaining, vec![&body_a]);
    let placed = crate::queries::placed::placed_instances(&lowered, &mut |_| {}).unwrap();
    let placed_ids: Vec<_> = placed.iter().map(|inst| inst.body.clone()).collect();
    assert_eq!(placed_ids, vec![body_a]);
}

#[test]
fn an_ignored_arena_charges_no_loss_when_it_holds_a_record() {
    let ir = unit_cube().expect("valid unit cube fixture");
    assert_eq!(ir.geometry.bodies.len(), 1);
    let mut dispositions = uniform_dispositions(ArenaDisposition::Written);
    dispositions.bodies = ArenaDisposition::Ignored;
    assert!(
        coverage_losses(&ir, ArenaCoverage::Declared(dispositions)).is_empty(),
        "an ignored arena is not an omission"
    );
    assert!(!ArenaDisposition::Ignored.carries());
    dispositions.bodies = ArenaDisposition::Omitted;
    let losses = coverage_losses(&ir, ArenaCoverage::Declared(dispositions));
    assert_eq!(losses.len(), 1, "{losses:?}");
}

#[test]
fn written_reported_dropped_and_complete_coverage_charge_no_loss() {
    let ir = unit_cube().expect("valid unit cube fixture");
    for coverage in [
        ArenaCoverage::Declared(uniform_dispositions(ArenaDisposition::Written)),
        ArenaCoverage::Declared(uniform_dispositions(ArenaDisposition::Reported)),
        ArenaCoverage::Declared(uniform_dispositions(ArenaDisposition::Dropped)),
        ArenaCoverage::Complete,
    ] {
        assert_eq!(coverage_losses(&ir, coverage), Vec::new(), "{coverage:?}");
    }
}

struct F3dCoverageEncoder(ArenaCoverage);

impl EncoderBackend for F3dCoverageEncoder {
    const FORMAT: FormatId = crate::format_id!("f3d");
    const NAME: &'static str = "F3D";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    type Target = DialectFree;
    const TARGET: DialectFree = DialectFree;

    fn plan_resolved(
        &self,
        _: &DecodeContext<'_>,
        _token: crate::native::NativeToken,
        input: EncodeInput<'_>,
        (): (),
    ) -> Result<ExportBody, CodecError> {
        Ok(ExportBody::synthesized(
            Vec::new(),
            input.ir,
            self.0,
            NativeDispositions::written(),
        ))
    }
}

fn finding(entity: Option<&str>, message: &str, severity: Severity) -> Finding {
    Finding {
        entity: entity.map(str::to_owned),
        ..Finding::new(
            Check::ReferentialIntegrity,
            crate::rule_name!("test.fixture-reference"),
            severity,
            message.into(),
        )
    }
}

struct Checked<'a> {
    ir: &'a CadIr,
    report: ValidationReport,
}

impl<'a> Checked<'a> {
    fn of(ir: &'a CadIr, findings: Vec<Finding>) -> Self {
        Self {
            ir,
            report: ValidationReport {
                findings,
                ..ValidationReport::new(crate::report::check::ValidationCoverage::default())
            },
        }
    }
}

impl super::CheckedDocument for Checked<'_> {
    fn input(&self) -> EncodeInput<'_> {
        EncodeInput::new(self.ir, None)
    }

    fn report(&self) -> &ValidationReport {
        &self.report
    }
}

#[test]
fn carried_errors_exclude_warnings_and_include_unlocated_errors() {
    let ir = CadIr::empty();
    let checked = Checked::of(
        &ir,
        vec![
            finding(None, "warning", Severity::Warning),
            finding(None, "error", Severity::Error),
            finding(Some("test:face#missing"), "missing", Severity::Blocking),
        ],
    );
    let plan = CoverageEncoder(ArenaCoverage::Declared(uniform_dispositions(
        ArenaDisposition::Dropped,
    )))
    .plan(EncodeInput::checked(&checked))
    .unwrap();
    assert_eq!(plan.carried_errors(), &checked.report.findings[1..]);
}

#[test]
fn carried_errors_follow_model_coverage_and_related_locations() {
    let ir = unit_cube().expect("valid cube");
    let face = ir.geometry.faces[0].identity();
    let edge = ir.geometry.edges[0].identity();
    let mut checked = Checked::of(
        &ir,
        vec![
            finding(Some(face), "invalid face", Severity::Error),
            finding(
                Some(face),
                &format!("invalid reference `{edge}`."),
                Severity::Error,
            ),
        ],
    );
    checked.report.findings[1].related.push(edge.to_owned());
    for (disposition, carries_face) in [
        (ArenaDisposition::Written, true),
        (ArenaDisposition::Reported, true),
        (ArenaDisposition::Dropped, false),
        (ArenaDisposition::Omitted, false),
        (ArenaDisposition::Ignored, false),
    ] {
        let mut dispositions = uniform_dispositions(ArenaDisposition::Written);
        dispositions.faces = disposition;
        let plan = CoverageEncoder(ArenaCoverage::Declared(dispositions))
            .plan(EncodeInput::checked(&checked))
            .unwrap();
        let expected = if carries_face {
            &checked.report.findings[..]
        } else {
            &checked.report.findings[1..]
        };
        assert_eq!(plan.carried_errors(), expected);
    }
}

#[test]
fn carried_errors_follow_native_format_and_complete_coverage() {
    let mut ir = CadIr::empty();
    let f3d_id = "f3d:test:asm-history#0";
    let nx_id = "nx:test:record#0";
    let record = |id: &str| {
        vec![crate::NativeRecord::new(
            crate::ids::Identity::new(id).expect("valid native identity"),
            serde_json::Map::default(),
        )
        .expect("valid native record")]
    };
    ir.native
        .namespace_any_mut(crate::codec_id!("f3d"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("asm_histories"),
            record(f3d_id),
        );
    ir.native
        .namespace_any_mut(crate::codec_id!("nx"))
        .arenas_mut()
        .insert(cadmpeg_core::nonblank_literal!("records"), record(nx_id));
    ir.finalize();
    let checked = Checked::of(
        &ir,
        vec![
            finding(Some(f3d_id), "invalid native record", Severity::Error),
            finding(Some(nx_id), "invalid native record", Severity::Error),
        ],
    );
    let declared = ArenaCoverage::Declared(uniform_dispositions(ArenaDisposition::Written));
    let f3d = F3dCoverageEncoder(declared)
        .plan(EncodeInput::checked(&checked))
        .unwrap();
    assert_eq!(f3d.carried_errors(), &checked.report.findings[..1]);
    let cadir = CoverageEncoder(declared)
        .plan(EncodeInput::checked(&checked))
        .unwrap();
    let complete = CoverageEncoder(ArenaCoverage::Complete)
        .plan(EncodeInput::checked(&checked))
        .unwrap();
    for plan in [cadir, complete] {
        assert_eq!(plan.carried_errors(), checked.report.findings);
    }
}

#[test]
fn cadir_encoder_writes_a_name_past_the_document_bound_by_its_native_name() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.set_scope(cadmpeg_core::decode::ContentScope::full());
    let face = |at: usize| ir.geometry.faces[at].id.as_str().to_owned();
    let (named, unnamed) = (face(0), face(1));
    let deep = (0..crate::bounds::MAX_DOCUMENT_DEPTH / 2).fold(
        cadmpeg_core::json!({"kind": "generated", "value": {"kind": "face", "feature": "test:design:feature#f"}}),
        |from, _| {
            cadmpeg_core::json!({"kind": "modified", "value": {"feature": "test:design:feature#f", "from": from}})
        },
    );
    let native =
        cadmpeg_core::json!({"codec": "test", "value": {"kind": "text", "value": "Face1"}});
    ir.design.names = json::from_value(cadmpeg_core::json!([
        [{"kind": "face", "value": named}, {"name": deep, "native": native}],
        [{"kind": "face", "value": unnamed}, {"name": deep}]
    ]))
    .unwrap();

    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, None))
        .expect("a name past the bound does not refuse the write");
    let unwritable = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "value.unwritable")
        .collect::<Vec<_>>();
    assert_eq!(unwritable.len(), 2, "{unwritable:?}");
    assert!(unwritable
        .iter()
        .all(|loss| loss.message.contains("design.names")));
    let mut encoded = Vec::new();
    plan.write_to(&mut encoded).unwrap();
    let written = CadIr::from_json(std::str::from_utf8(&encoded).unwrap()).unwrap();
    assert_eq!(
        crate::hash::finite_json::to_json_value(&written.design.names).unwrap(),
        cadmpeg_core::json!([[{"kind": "face", "value": named}, {"native": native}]])
    );
    assert_eq!(written.geometry.faces.len(), ir.geometry.faces.len());
}

fn lossy_encoder(
    losses: Vec<crate::report::loss::LossNote>,
) -> CadirBackend<
    false,
    impl Fn(&DecodeContext<'_>, EncodeInput<'_>) -> Result<ExportBody, CodecError>,
> {
    cadir_backend(move |_, input| {
        let mut body = synthesized_body(input.ir);
        body.losses.clone_from(&losses);
        Ok(body)
    })
}

fn empty_output() -> CadirBackend<
    false,
    impl Fn(&DecodeContext<'_>, EncodeInput<'_>) -> Result<ExportBody, CodecError>,
> {
    lossy_encoder(vec![super::output_empty("the test output holds nothing")])
}

fn refused_write(error: EncodeError) -> super::StrictWriteRejection {
    match error {
        EncodeError::StrictRejected(rejection) => rejection,
        other => panic!("expected a strict refusal, got {other}"),
    }
}

#[test]
fn a_severity_floor_refuses_the_write_before_any_byte() {
    let ir = CadIr::empty();
    let strictness = Strictness {
        floor: Some(Severity::Info),
        ..Strictness::default()
    };
    let rejection = refused_write(
        empty_output()
            .plan(EncodeInput::new(&ir, None).with_strictness(&strictness))
            .unwrap_err(),
    );
    assert_eq!(code_name(&rejection.loss().code), "export:output.empty");
    assert_eq!(
        rejection.report().losses[rejection.entry()],
        *rejection.loss()
    );
}

#[test]
fn a_refused_code_refuses_the_write_and_another_code_admits_it() {
    let ir = CadIr::empty();
    let refusing = Strictness::default().with_code("export:output.empty");
    let rejection = refused_write(
        empty_output()
            .plan(EncodeInput::new(&ir, None).with_strictness(&refusing))
            .unwrap_err(),
    );
    assert_eq!(code_name(&rejection.loss().code), "export:output.empty");

    let other = Strictness::default().with_code("export:record.invalid");
    empty_output()
        .plan(EncodeInput::new(&ir, None).with_strictness(&other))
        .unwrap();
}

#[test]
fn a_pinned_strictness_refuses_a_loss_that_reaches_its_strict_floor() {
    let ir = CadIr::empty();
    let kind: crate::report::loss::LossKind = crate::report::loss::NamespacedLossKind::new(
        crate::loss_namespace!("test"),
        "synthetic.reject-floor",
        crate::report::loss::LossTaxonomy::TopologyNotTransferred,
    )
    .with_strict_floor(Some(crate::report::Severity::Warning))
    .into();
    let encoder = lossy_encoder(vec![crate::report::loss::LossNote::new(
        kind.clone(),
        "synthetic reject floor",
    )]);
    let pinned = Strictness {
        pinned: true,
        ..Strictness::default()
    };
    let rejection = refused_write(
        encoder
            .plan(EncodeInput::new(&ir, None).with_strictness(&pinned))
            .unwrap_err(),
    );
    assert_eq!(rejection.loss().code, kind);

    let unpinned = crate::report::loss::LossKind::shared(
        crate::report::loss::LossTaxonomy::ParametricRecordOmitted,
    );
    assert_eq!(unpinned.strict_floor(), None);
    lossy_encoder(vec![crate::report::loss::LossNote::new(
        unpinned,
        "a loss with no strict floor",
    )])
    .plan(EncodeInput::new(&ir, None).with_strictness(&pinned))
    .unwrap();
}

#[test]
fn the_wrapper_charges_each_carried_error_of_the_validation() {
    let ir = CadIr::empty();
    let checked = Checked::of(
        &ir,
        vec![
            finding(None, "warning", Severity::Warning),
            finding(None, "error", Severity::Error),
        ],
    );
    let plan = lossy_encoder(Vec::new())
        .plan(EncodeInput::checked(&checked))
        .unwrap();
    let charged = plan
        .report()
        .losses
        .iter()
        .filter(|loss| code_name(&loss.code) == "export:record.invalid")
        .count();
    assert_eq!(charged, 1);

    let refusing = Strictness::default().with_code("export:record.invalid");
    let rejection = refused_write(
        lossy_encoder(Vec::new())
            .plan(EncodeInput::checked(&checked).with_strictness(&refusing))
            .unwrap_err(),
    );
    assert!(rejection.loss().message.contains("error"));
}

/// The errors of a check and the statement that a document is unedited hold
/// for that document only.
#[test]
fn a_derived_document_keeps_nothing_stated_of_the_first() {
    let first = CadIr::empty();
    let other = unit_cube().expect("valid cube");
    let checked = Checked::of(&first, vec![finding(None, "error", Severity::Error)]);
    let input = EncodeInput::checked(&checked)
        .unedited()
        .with_spool(&cadmpeg_core::decode::MemorySpool)
        .derived(&other);
    assert_eq!(input.ir(), &other);
    assert!(!input.unedited);
    assert!(input.spool.is_none());
    let plan = CoverageEncoder(ArenaCoverage::Complete)
        .plan(input)
        .unwrap();
    assert!(plan.carried_errors().is_empty());
}

/// The depth ceiling bounds one part of a decode, but a write gives up no
/// part: its refusal has session scope (§2.5).
#[test]
fn a_write_refusal_has_session_scope() {
    let ir = CadIr::empty();
    let mut limits = cadmpeg_core::decode::ResourceLimits::desktop();
    limits.max_recursion_depth = 0;
    let nesting = cadir_backend::<false, _>(|ctx, input| {
        let _level = ctx.enter_nested("test nesting")?;
        Ok(synthesized_body(input.ir))
    });
    let Err(EncodeError::ResourceLimit(limit)) =
        nesting.plan(EncodeInput::new(&ir, None).with_limits(limits))
    else {
        panic!("the depth ceiling refuses the write");
    };
    assert_eq!(
        limit.dimension,
        cadmpeg_core::decode::ResourceDimension::RecursionDepth
    );
    assert_eq!(limit.scope, cadmpeg_core::decode::LimitScope::Session);
}

struct ReusingEncoder {
    patch: bool,
    cause: Option<crate::report::export::SynthesisCause>,
}

impl EncoderBackend for ReusingEncoder {
    const FORMAT: FormatId = crate::format_id!("test");
    const NAME: &'static str = "test";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = true;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    type Target = DialectFree;
    const TARGET: DialectFree = DialectFree;

    fn plan_resolved(
        &self,
        _: &DecodeContext<'_>,
        _token: crate::native::NativeToken,
        input: EncodeInput<'_>,
        (): (),
    ) -> Result<ExportBody, CodecError> {
        let mut body = synthesized_body(input.ir);
        if self.patch {
            body.write_path = WritePath::Patched {
                consumption: PatchConsumption::Replayed,
            };
        }
        body.synthesis_cause.clone_from(&self.cause);
        Ok(body)
    }
}

fn test_format_source() -> CadIr {
    let mut ir = CadIr::empty();
    ir.source = Some(
        json::from_value(cadmpeg_core::json!({
            "identity": {"kind": "unclassified", "format": "test"},
            "attributes": {},
        }))
        .unwrap(),
    );
    ir
}

fn declined(reason: &str) -> crate::report::export::SynthesisCause {
    crate::report::export::SynthesisCause::PatchDeclined {
        reason: reason.to_owned(),
    }
}

#[test]
fn a_source_reusing_writer_records_why_it_synthesized_a_same_format_file() {
    let ir = test_format_source();
    let encoder = ReusingEncoder {
        patch: false,
        cause: Some(declined("the edit has no patch")),
    };
    let plan = encoder.plan(EncodeInput::new(&ir, None)).unwrap();
    assert_eq!(
        plan.report().synthesis_cause(),
        Some(&declined("the edit has no patch"))
    );
}

#[test]
fn a_same_format_synthesis_with_no_stated_cause_records_the_fidelity_reason() {
    let ir = test_format_source();
    let encoder = ReusingEncoder {
        patch: false,
        cause: None,
    };
    let plan = encoder.plan(EncodeInput::new(&ir, None)).unwrap();
    assert_eq!(
        plan.report().synthesis_cause(),
        Some(&declined("the encode holds no source fidelity"))
    );
}

struct ReusingCatalogEncoder;

impl EncoderBackend for ReusingCatalogEncoder {
    const FORMAT: FormatId = crate::format_id!("test");
    const NAME: &'static str = "test";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = true;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    type Target = Catalog;
    const TARGET: Catalog = crate::write_catalog!(CATALOG_WRITE_TARGETS, Some(1));

    fn plan_resolved(
        &self,
        _: &DecodeContext<'_>,
        _token: crate::native::NativeToken,
        input: EncodeInput<'_>,
        _: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        Ok(synthesized_body(input.ir))
    }
}

#[test]
fn a_synthesis_that_displaces_the_source_dialect_records_the_displacement() {
    let ir = test_format_source();
    let plan = ReusingCatalogEncoder
        .plan(EncodeInput::new(&ir, None))
        .unwrap();
    assert!(plan
        .report()
        .losses
        .iter()
        .any(|loss| code_name(&loss.code) == "target.source-dialect-displaced"));
    assert_eq!(
        plan.report().synthesis_cause(),
        Some(&declined("the write target displaces the source dialect"))
    );
}

#[test]
fn an_io_failure_before_the_destination_is_written_is_no_destination_io() {
    let ir = CadIr::empty();
    let error = cadir_backend::<false, _>(|_, _| {
        Err(CodecError::Io(std::io::Error::other("scratch file")))
    })
    .plan(EncodeInput::new(&ir, None))
    .unwrap_err();
    assert!(!matches!(error, EncodeError::Io(_)), "got {error:?}");
}

#[test]
fn a_failed_write_to_the_destination_is_io() {
    struct Refusing;
    impl std::io::Write for Refusing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("destination"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let ir = unit_cube().unwrap();
    let plan = CadirEncoder.plan(EncodeInput::new(&ir, None)).unwrap();
    assert!(matches!(
        plan.write_to(&mut Refusing),
        Err(EncodeError::Io(_))
    ));
}

fn negated_parameter(key: &str, depth: usize) -> crate::design::parameter::DesignParameter {
    use crate::design::expr::{Expression, Neutral, Node, UnaryOp};
    crate::design::parameter::DesignParameter {
        name: Some(cadmpeg_core::text::NonBlankString::new(key).unwrap()),
        kind: Some(crate::design::units::ValueKind::Boolean),
        ..crate::design::parameter::DesignParameter::new(
            format!("test:design:parameter#{key}").try_into().unwrap(),
            "test:design:definition#part".to_owned().try_into().unwrap(),
            crate::design::parameter::ParameterDefinition::Expression(Expression::Neutral(
                Neutral(
                    (1..depth).fold(Node::Boolean(true), |operand, _| Node::Unary {
                        op: UnaryOp::Not,
                        operand: Box::new(operand),
                    }),
                ),
            )),
        )
    }
}

/// An expression past the bound of §2.5 is content CADIR cannot hold (§3.4):
/// the writer states it `Source` with no tokens, the partial form of §3.3,
/// and the bytes it writes read back.
#[test]
fn the_cadir_writer_restates_an_expression_past_its_bound() {
    let mut ir = unit_cube().unwrap();
    ir.design.parameters.push(negated_parameter(
        "within",
        crate::bounds::MAX_EXPRESSION_DEPTH,
    ));
    ir.design.parameters.push(negated_parameter(
        "past",
        crate::bounds::MAX_EXPRESSION_DEPTH + 1,
    ));
    assert!(matches!(
        ir.to_canonical_json(),
        Err(crate::hash::finite_json::CanonicalJsonError::PastBound {
            bound: crate::bounds::Bound::Expression,
            ..
        })
    ));
    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, None))
        .expect("a record past a bound does not refuse the write");
    let unwritable = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "value.unwritable")
        .collect::<Vec<_>>();
    let [loss] = unwritable.as_slice() else {
        panic!("one loss for the one record: {unwritable:?}");
    };
    assert!(
        loss.message.contains("test:design:parameter#past")
            && loss.message.contains("design.parameters")
            && !loss.message.contains("#within"),
        "{}",
        loss.message
    );
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    let read = CadIr::from_json(std::str::from_utf8(&written).unwrap())
        .expect("the written bytes read back");
    let definition = |key: &str| {
        read.design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == format!("test:design:parameter#{key}"))
            .map(|parameter| parameter.definition.clone())
            .unwrap()
    };
    assert_eq!(
        definition("within"),
        negated_parameter("within", crate::bounds::MAX_EXPRESSION_DEPTH).definition
    );
    assert!(matches!(
        definition("past"),
        crate::design::parameter::ParameterDefinition::Expression(
            crate::design::expr::Expression::Source { tokens, .. }
        ) if tokens.is_empty()
    ));
}
