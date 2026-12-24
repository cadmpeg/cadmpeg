// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic `FCStd` archive fixtures for crate tests.

use cadmpeg_core::serde_erase::json;

pub(crate) mod brep_text;
pub(crate) mod test_archive;

/// The `.FCStd` fixtures of the `FreeCAD` corpus, in path order.
pub(crate) fn corpus_fixtures() -> Vec<std::path::PathBuf> {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/freecad_fcstd/fixtures");
    let mut paths: Vec<_> = std::fs::read_dir(&fixtures)
        .expect("FreeCAD corpus fixtures")
        .map(|entry| entry.expect("fixture entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "FCStd")
        })
        .collect();
    paths.sort();
    paths
}

/// Whether `feature` is the design feature of the object named `name`.
pub(crate) fn of_object(feature: &cadmpeg_ir::design::feature::Feature, name: &str) -> bool {
    feature
        .native_ref
        .as_ref()
        .is_some_and(|object| object.as_str() == crate::native::native_id("object", name))
}

/// The records of the native `FreeCAD` arena `arena`.
#[track_caller]
pub(crate) fn native_arena<T: serde::de::DeserializeOwned>(
    ir: &cadmpeg_ir::CadIr,
    arena: &str,
) -> Vec<T> {
    ir.native
        .namespace_any("fcstd")
        .expect("namespace")
        .arena_as::<T>(arena)
        .expect("typed arena")
}

/// An `App::PropertyLinkList` property `name` that links `objects` in order.
pub(crate) fn link_list_property(name: &str, objects: &[&str]) -> String {
    let links = objects
        .iter()
        .map(|object| format!(r#"<Link value="{object}"/>"#))
        .collect::<Vec<_>>()
        .concat();
    format!(
        r#"<Property name="{name}" type="App::PropertyLinkList"><LinkList count="{}">{links}</LinkList></Property>"#,
        objects.len()
    )
}

/// The design feature of the object named `name`.
#[track_caller]
pub(crate) fn feature_of<'ir>(
    ir: &'ir cadmpeg_ir::CadIr,
    name: &str,
) -> &'ir cadmpeg_ir::design::feature::Feature {
    ir.design
        .features
        .iter()
        .find(|feature| of_object(feature, name))
        .unwrap_or_else(|| panic!("no feature of object {name}"))
}

/// Decodes `bytes` once per process and shares the immutable result across
/// read-only fixture checks inside this test binary.
pub(crate) fn cached_full_decode(
    bytes: &[u8],
) -> Result<std::sync::Arc<cadmpeg_ir::codec::DecodeResult>, String> {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};

    #[allow(clippy::type_complexity)]
    static CACHE: OnceLock<
        Mutex<
            HashMap<[u8; 32], Arc<OnceLock<Result<Arc<cadmpeg_ir::codec::DecodeResult>, String>>>>,
        >,
    > = OnceLock::new();
    let digest = cadmpeg_ir::hash::sha256(bytes);
    let slot = {
        let mut map = CACHE
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        map.entry(digest)
            .or_insert_with(|| Arc::new(OnceLock::new()))
            .clone()
    };
    slot.get_or_init(|| {
        crate::FcstdCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .map(Arc::new)
            .map_err(|error| error.to_string())
    })
    .clone()
}

pub(crate) fn assert_retained_refusal_at<T>(
    input: &[u8],
    operation: &str,
    decode: impl Fn(&cadmpeg_core::decode::DecodeContext<'_>) -> Result<T, cadmpeg_core::CodecError>,
) {
    use cadmpeg_core::decode::{DecodePolicy, ResourceDimension};
    cadmpeg_test_support::refusal::resource_limit_at(
        ResourceDimension::RetainedBytes,
        operation,
        |cap| {
            let mut policy = DecodePolicy::default();
            policy.limits.max_retained_bytes = cap;
            cadmpeg_core::decode::test_support::with_decode_context(input, &policy, &decode)
        },
    );
}

pub(crate) fn validate_native(
    ir: &cadmpeg_ir::document::CadIr,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    let bytes = json::to_vec(ir).expect("test document serializes");
    with_service_context(&bytes, |ctx| {
        crate::validate_native(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::FcstdCodec),
            ir,
        )
        .expect("validate the native records")
    })
}

/// Decodes the whole model of `bytes` for a caller that reads no native
/// namespace.
pub(crate) fn decode_without_native(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_core::decode::{DecodeDemand, NativeDemand};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    crate::FcstdCodec
        .decode(
            &mut std::io::Cursor::new(bytes),
            &DecodeOptions {
                demand: DecodeDemand::everything().with_native(NativeDemand::None),
                ..DecodeOptions::default()
            },
        )
        .expect("decode without the native namespaces")
}

/// The identities of the stored property records of `ir`.
pub(crate) fn stored_properties(
    ir: &cadmpeg_ir::document::CadIr,
) -> std::collections::BTreeSet<String> {
    ir.native
        .namespace_any("fcstd")
        .expect("fcstd namespace")
        .arena_as::<crate::native::PropertyRecord>("properties")
        .expect("property records")
        .into_iter()
        .map(|property| property.id)
        .collect()
}

/// The exact-shape payloads of a decoded document, parsed from its retained
/// properties and entries as the decoder parses them.
pub(crate) fn shape_payloads(
    ir: &cadmpeg_ir::document::CadIr,
) -> Vec<crate::brep::ShapePayloadRecord> {
    let properties = native_arena::<crate::native::PropertyRecord>(ir, "properties");
    let entries = native_arena::<crate::native::EntryRecord>(ir, "entries");
    with_service_context(&[], |ctx| {
        crate::brep::parse_payloads(ctx, &properties, &entries).expect("parse shape payloads")
    })
}

/// The carrier census of each exact-shape payload of a decoded document.
pub(crate) fn carrier_census(
    ir: &cadmpeg_ir::document::CadIr,
) -> Vec<crate::brep::CarrierCensusRecord> {
    let properties = native_arena::<crate::native::PropertyRecord>(ir, "properties");
    let entries = native_arena::<crate::native::EntryRecord>(ir, "entries");
    with_service_context(&[], |ctx| {
        crate::brep::parsed_carrier_census(ctx, &properties, &entries)
            .expect("parse shape payloads")
            .expect("count shape payloads")
    })
}

/// Run `run` in a decode session over an empty root under the default policy.
pub(crate) fn with_default_context<T>(
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        &[],
        &cadmpeg_core::decode::DecodePolicy::default(),
        run,
    )
}

pub(crate) fn with_service_context<T>(
    input: &[u8],
    use_context: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        input,
        &cadmpeg_core::decode::DecodePolicy::service(),
        use_context,
    )
}

/// Builds a checked entry with its content digest for synthetic fixtures.
pub(crate) fn entry_record(
    id: String,
    name: String,
    role: cadmpeg_core::container::ContainerRole,
    references: Vec<String>,
    data: Vec<u8>,
) -> crate::native::EntryRecord<'static> {
    crate::native::EntryRecord::new(id, name, role, references, data).expect("valid entry fixture")
}

/// The raw-DEFLATE stream of `bytes`.
pub(crate) fn deflate(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).expect("deflate into memory");
    encoder.finish().expect("deflate into memory")
}

pub(crate) fn non_component_losses(
    report: &cadmpeg_ir::report::decode::DecodeReport,
) -> Vec<&cadmpeg_ir::report::loss::LossNote> {
    report
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() != "design.component-unstated")
        .collect()
}

pub(crate) fn non_placement_losses(
    report: &cadmpeg_ir::report::decode::DecodeReport,
) -> Vec<&cadmpeg_ir::report::loss::LossNote> {
    non_component_losses(report)
        .into_iter()
        .filter(|loss| loss.code.local_code() != "feature.primitive-placement-unresolved")
        .collect()
}

pub(crate) fn assert_native_feature_losses(
    result: &cadmpeg_ir::codec::DecodeResult,
    names: &[&str],
    native_code: &str,
    ignore_placement: bool,
) {
    let features = names
        .iter()
        .map(|name| {
            result
                .ir()
                .design
                .features
                .iter()
                .find(|feature| crate::test_support::of_object(feature, name))
                .expect("feature")
        })
        .collect::<Vec<_>>();
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code.local_code() != "design.component-unstated"
                && (!ignore_placement
                    || loss.code.local_code() != "feature.primitive-placement-unresolved")
        })
        .collect::<Vec<_>>();
    for feature in &features {
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code.local_code() == native_code
                    && loss
                        .provenance
                        .as_ref()
                        .and_then(|provenance| provenance.tag.as_deref())
                        == feature
                            .native_ref
                            .as_ref()
                            .map(cadmpeg_ir::ids::Identity::as_str))
                .count(),
            1,
            "{losses:?}"
        );
    }
    for loss in losses {
        assert_eq!(loss.code.namespace(), "fcstd");
        if loss.code.local_code() == native_code {
            assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Blocking);
            assert!(features.iter().any(|feature| loss
                .provenance
                .as_ref()
                .and_then(|provenance| provenance.tag.as_deref())
                == feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)));
        } else {
            assert_eq!(loss.code.local_code(), "feature.native-value-omitted");
            assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
            assert!(
                features
                    .iter()
                    .any(|feature| loss.message.contains(feature.id.as_str())),
                "{loss:?}"
            );
        }
    }
}

/// `ir` with its geometry replaced by the state that object `object` stores
/// (§5.4): the state after its feature, which an evaluation or the current
/// state at the feature's position holds, or, with `tool`, the feature's
/// tool body.
pub(crate) fn state_of(
    ir: &cadmpeg_ir::CadIr,
    object: &str,
    tool: bool,
) -> Option<cadmpeg_ir::CadIr> {
    use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
    let native = format!("fcstd:native:object#{object}");
    let feature = ir.design.features.iter().find(|feature| {
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(native.as_str())
    })?;
    let of = if tool {
        Evaluated::Tool(feature.id.clone())
    } else {
        Evaluated::State(Position::After(Member::Feature(feature.id.clone())))
    };
    let records = match ir
        .design
        .evaluations
        .iter()
        .find(|evaluation| evaluation.of == of)
    {
        Some(evaluation) => ir
            .resolved_evaluation_state(
                &evaluation.id,
                &cadmpeg_core::decode::ResourceLimits::default(),
            )
            .ok()?
            .records()
            .clone(),
        None => {
            let Evaluated::State(at) = of else {
                return None;
            };
            let scope = ir.design.scopes.first()?;
            ir.resolved_current_state(&scope.definition, &at)
                .ok()?
                .records()
                .clone()
        }
    };
    let mut state = ir.clone();
    state.geometry = records;
    Some(state)
}

/// The presentation of the annotation object `name`.
pub(crate) fn presentation<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> (
    &'a cadmpeg_ir::pmi::PmiAnnotation,
    &'a cadmpeg_ir::pmi::Presentation,
) {
    let annotation = pmi(ir, &format!("#{name}:presentation"));
    match &annotation.definition {
        cadmpeg_ir::pmi::PmiDefinition::Presentation(presentation) => (annotation, presentation),
        other => panic!("{name} is {other:?}"),
    }
}

/// The dimension of the dimension object `name`.
pub(crate) fn dimension<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> (
    &'a cadmpeg_ir::pmi::PmiAnnotation,
    &'a cadmpeg_ir::pmi::PmiDimension,
) {
    let annotation = pmi(ir, &format!("#{name}:dimension"));
    match &annotation.definition {
        cadmpeg_ir::pmi::PmiDefinition::Dimension(dimension) => (annotation, dimension),
        other => panic!("{name} is {other:?}"),
    }
}

/// The value that the dimension of `name` states, with its display.
pub(crate) fn value_and_anchors(
    ir: &cadmpeg_ir::CadIr,
    name: &str,
) -> (Option<f64>, Vec<[f64; 2]>) {
    let value = dimension(ir, name)
        .1
        .literal_nominal()
        .map(|nominal| nominal.value.get());
    let anchors = match &presentation(ir, name).1.form {
        Some(cadmpeg_ir::pmi::PresentationForm::Dimension(display)) => {
            display.anchors.iter().map(|point| point.get()).collect()
        }
        other => panic!("{name} is drawn as {other:?}"),
    };
    (value, anchors)
}

fn pmi<'a>(ir: &'a cadmpeg_ir::CadIr, suffix: &str) -> &'a cadmpeg_ir::pmi::PmiAnnotation {
    ir.model
        .pmi
        .iter()
        .find(|annotation| annotation.id.as_str().ends_with(suffix))
        .unwrap_or_else(|| panic!("{suffix}"))
}

/// Decodes `bytes` under the default options and checks the document.
pub(crate) fn decode_valid(bytes: &[u8]) -> cadmpeg_ir::CadIr {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    let decoded = crate::FcstdCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    test_archive::assert_valid_document(decoded.ir());
    decoded.ir().clone()
}
