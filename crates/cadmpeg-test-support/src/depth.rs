// SPDX-License-Identifier: Apache-2.0
//! Depth harness: a geometry-depth decode agrees with the full decode on
//! everything a geometry encoder reads.
//!
//! [`assert_geometry_agrees_with_full`] decodes every input at
//! [`DecodeDepth::Design`] and at [`DecodeDepth::Geometry`] through the public
//! [`Codec::decode`] path and asserts that:
//!
//! - each document's scope holds every class its decode requested;
//! - the documents agree on every arena outside the design and process
//!   classes, on units, on tolerances, and on source identity, except that
//!   the geometry document names the feature a view shows by that feature's
//!   own native name;
//! - every validation finding over the geometry document, neutral and
//!   codec-native, is also a finding over the full one, so each of its
//!   references, `native_ref` included, resolves wherever the full one's does;
//! - the geometry decode's loss codes are a subset of the full decode's, with
//!   `decode/depth.not-delivered` added for the design the source holds
//!   beyond the geometry depth (§2.1), and charged only where the full decode
//!   holds or marks a class the geometry scope lacks;
//! - where the geometry decode keeps the whole file's bytes, each class it
//!   cut is marked `untyped` in its sidecar.
//!
//! The comparison is exact. Both decodes run in one process over the same
//! bytes, so a cut that leaves geometry untouched reproduces it bit for bit.
//! Native namespaces are not compared: a cut may drop the native records that
//! only design projection derives. The sidecars, whose content digests cover
//! the whole document, are not compared either. A cut is sound because the
//! cut marks the bytes it keeps undecoded, and the source format's own writer
//! reports each file that carries them (`export:source.carried`).
//!
//! A codec without a cut delivers `Full` for the geometry request and passes on
//! the same terms; [`DepthSummary::cut`] counts the inputs where it did not.
//!
//! [`assert_geometry_agrees_with_full_omitting`] takes an [`Omission`]: the
//! entries of the full document that a codec's geometry decode is allowed to
//! leave out. The documents must agree on everything else.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::validate::validate_neutral;
use cadmpeg_ir::{ArenaName, CadIr};
use serde_json::Value;

/// Outcome counts of one depth-harness run.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DepthSummary {
    /// Inputs compared.
    pub inputs: usize,
    /// Inputs whose geometry request delivered [`DecodeDepth::Geometry`].
    pub cut: usize,
    /// Inputs both decodes refused with the same message.
    pub refused: usize,
}

/// Decodes every input at full and at geometry depth and asserts the two agree
/// outside the design arenas.
///
/// `inputs` are `(name, bytes)` pairs, as [`crate::golden::Harness`] yields
/// them. Every divergence is collected before the assertion, so one run names
/// every input that fails.
///
/// # Panics
///
/// Panics when `inputs` is empty, or when any input violates one of the checks
/// in the module documentation.
pub fn assert_geometry_agrees_with_full<N: AsRef<str>>(
    codec: &dyn Codec,
    inputs: &[(N, Vec<u8>)],
) -> DepthSummary {
    assert_geometry_agrees_with_full_omitting(codec, inputs, |_, _, _| {})
}

/// Removes from `full_outside`, the full document's members outside the
/// design arenas as JSON, the entries that the geometry decode of the same
/// bytes is allowed to leave out.
pub type Omission = fn(full: &CadIr, geometry: &CadIr, full_outside: &mut Value);

/// [`assert_geometry_agrees_with_full`], where the geometry decode can leave
/// out of the full document what `omission` removes.
///
/// # Panics
///
/// Panics as [`assert_geometry_agrees_with_full`] does.
pub fn assert_geometry_agrees_with_full_omitting<N: AsRef<str>>(
    codec: &dyn Codec,
    inputs: &[(N, Vec<u8>)],
    omission: Omission,
) -> DepthSummary {
    assert!(
        !inputs.is_empty(),
        "no input to compare; the depth harness would pass vacuously"
    );
    let mut summary = DepthSummary::default();
    let mut failures = Vec::new();
    for (name, bytes) in inputs {
        let name = name.as_ref();
        summary.inputs += 1;
        match (
            decode(codec, bytes, DecodeDepth::Design),
            decode(codec, bytes, DecodeDepth::Geometry),
        ) {
            (Ok(full), Ok(geometry)) => {
                if geometry.report().depth() == DecodeDepth::Geometry {
                    summary.cut += 1;
                }
                failures.extend(
                    compare(codec, bytes, &full, &geometry, omission)
                        .into_iter()
                        .map(|failure| format!("{name}: {failure}")),
                );
            }
            (Err(full), Err(geometry)) if full.to_string() == geometry.to_string() => {
                summary.refused += 1;
            }
            (Err(full), Err(geometry)) => failures.push(format!(
                "{name}: the decodes refused differently: full `{full}`, geometry `{geometry}`"
            )),
            (Ok(_), Err(geometry)) => failures.push(format!(
                "{name}: only the geometry decode refused: {geometry}"
            )),
            (Err(full), Ok(_)) => {
                failures.push(format!("{name}: only the full decode refused: {full}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} input(s) diverge between full and geometry decodes:\n{}",
        failures.len(),
        inputs.len(),
        failures.join("\n")
    );
    summary
}

/// [`assert_geometry_agrees_with_full`] for one input whose full decode the
/// caller holds. Returns the geometry decode.
///
/// # Panics
///
/// Panics when the geometry decode refuses, or when it violates one of the
/// checks in the module documentation.
pub fn assert_geometry_agrees_with_decoded(
    codec: &dyn Codec,
    bytes: &[u8],
    full: &DecodeResult,
) -> DecodeResult {
    let geometry = decode(codec, bytes, DecodeDepth::Geometry)
        .unwrap_or_else(|error| panic!("only the geometry decode refused: {error}"));
    let failures = compare(codec, bytes, full, &geometry, |_, _, _| {});
    assert!(
        failures.is_empty(),
        "the full and geometry decodes diverge:\n{}",
        failures.join("\n")
    );
    geometry
}

/// Decodes `bytes` at each depth and asserts that the document records the
/// scope that depth requests.
///
/// # Panics
///
/// Panics when a decode refuses or records another scope.
pub fn assert_each_depth_records_its_scope(codec: &dyn Codec, bytes: &[u8]) {
    let mut failures = Vec::new();
    for depth in [
        DecodeDepth::Container,
        DecodeDepth::Geometry,
        DecodeDepth::Design,
        DecodeDepth::Design,
    ] {
        match decode(codec, bytes, depth) {
            Ok(result) => {
                if result.ir().scope() != depth.scope() {
                    failures.push(format!(
                        "a {depth} decode recorded {:?}",
                        result.ir().scope()
                    ));
                }
            }
            Err(error) => failures.push(format!("a {depth} decode refused: {error}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn decode(
    codec: &dyn Codec,
    bytes: &[u8],
    depth: DecodeDepth,
) -> Result<DecodeResult, DecodeFailure> {
    codec.decode(
        &mut Cursor::new(bytes),
        &DecodeOptions {
            demand: depth.into(),
            ..DecodeOptions::default()
        },
    )
}

fn compare(
    codec: &dyn Codec,
    bytes: &[u8],
    full: &DecodeResult,
    geometry: &DecodeResult,
    omission: Omission,
) -> Vec<String> {
    let mut failures = Vec::new();
    for (requested, result) in [
        (DecodeDepth::Design, full),
        (DecodeDepth::Geometry, geometry),
    ] {
        for class in result.ir().scope().missing_from(requested.scope()) {
            failures.push(format!(
                "a {requested} request did not deliver the {class} class"
            ));
        }
    }
    failures.extend(unmarked_cut_classes(bytes, full, geometry));
    let mut outside = [outside_design(full.ir()), outside_design(geometry.ir())];
    leave_out_shown_features(full.ir(), geometry.ir(), &mut outside);
    omission(full.ir(), geometry.ir(), &mut outside[0]);
    let [full_outside, geometry_outside] = &outside;
    if let Some(path) = first_difference(full_outside, geometry_outside) {
        failures.push(format!(
            "the documents differ outside the design arenas at `{path}`"
        ));
    }
    match (
        findings(codec, bytes, full.ir()),
        findings(codec, bytes, geometry.ir()),
    ) {
        (Ok(full), Ok(geometry)) => {
            let extra = geometry.difference(&full).cloned().collect::<Vec<_>>();
            if !extra.is_empty() {
                failures.push(format!(
                    "validation finds over the geometry document what it does not over the full one: {}",
                    extra.join("; ")
                ));
            }
        }
        (Err(error), _) | (_, Err(error)) => {
            failures.push(format!("validation refused: {error}"));
        }
    }
    let full_codes = loss_codes(full);
    let extra = loss_codes(geometry)
        .difference(&full_codes)
        .filter(|code| code.as_str() != DEPTH_NOT_DELIVERED)
        .cloned()
        .collect::<Vec<_>>();
    if !extra.is_empty() {
        failures.push(format!(
            "the geometry decode reports loss codes the full decode does not: {}",
            extra.join(", ")
        ));
    }
    if loss_codes(geometry).contains(DEPTH_NOT_DELIVERED)
        && !full_codes.contains(DEPTH_NOT_DELIVERED)
        && !ArenaClass::ALL.into_iter().any(|class| {
            !geometry.ir().scope().holds(class)
                && (full.ir().populated_arena(class).is_some()
                    || full.source_fidelity().unrepresented().contains(&class))
        })
    {
        failures.push(format!(
            "the geometry decode charges `{DEPTH_NOT_DELIVERED}` for a class the full decode \
             neither holds nor marks"
        ));
    }
    failures
}

/// Each class the geometry decode cut and left unmarked although it keeps the
/// whole file's bytes.
///
/// A class is cut where the geometry document's scope lacks it and the full
/// decode holds a record of it or marks it. Bytes a decode keeps but does not
/// decode carry the `untyped` mark, so the source format's writer reports
/// content the document does not hold when it carries those bytes.
fn unmarked_cut_classes(bytes: &[u8], full: &DecodeResult, geometry: &DecodeResult) -> Vec<String> {
    let whole_file = cadmpeg_core::decode::u64_from_index(bytes.len());
    let keeps_whole_file = geometry
        .source_fidelity()
        .retained_records()
        .values()
        .any(|record| {
            record.data().is_some() && record.offset() == 0 && record.byte_len() == whole_file
        });
    if !keeps_whole_file {
        return Vec::new();
    }
    let full_marks = full.source_fidelity().unrepresented();
    let geometry_marks = geometry.source_fidelity().unrepresented();
    ArenaClass::ALL
        .into_iter()
        .filter(|class| {
            !geometry.ir().scope().holds(*class)
                && (full.ir().populated_arena(*class).is_some() || full_marks.contains(class))
                && !geometry_marks.contains(class)
        })
        .map(|class| {
            format!(
                "the geometry decode keeps the whole file's bytes but neither holds nor marks \
                 the {class} class the full decode holds"
            )
        })
        .collect()
}

/// The document's members outside its scope, design arenas, and
/// native namespaces, as JSON.
fn outside_design(ir: &CadIr) -> Value {
    fn member<T: serde::Serialize>(value: &T) -> Value {
        cadmpeg_ir::hash::finite_json::to_json_value(value).expect("serialize decoded document")
    }
    let mut document = serde_json::Map::from_iter([
        ("fragment".to_owned(), member(&ir.fragment)),
        ("source".to_owned(), member(&ir.source)),
        ("tolerances".to_owned(), member(&ir.tolerances)),
        ("geometry".to_owned(), member(&ir.geometry)),
        ("model".to_owned(), member(&ir.model)),
    ]);
    for arena in ArenaName::ALL {
        if arena.class() != ArenaClass::Model {
            if let Some(Value::Object(home)) = document.get_mut(arena.home().as_str()) {
                home.remove(arena.as_str());
            }
        }
    }
    Value::Object(document)
}

/// Leaves out of both documents the entity of each `shows` entry that the
/// full one states as a feature and the geometry one by the native name of
/// that feature, the key of its `native_ref`. A geometry decode holds no
/// feature.
fn leave_out_shown_features(full: &CadIr, geometry: &CadIr, outside: &mut [Value; 2]) {
    let names = full
        .design
        .features
        .iter()
        .filter_map(|feature| {
            let (_, key) = feature.native_ref.as_ref()?.as_str().split_once('#')?;
            Some((&feature.id, key))
        })
        .collect::<BTreeMap<_, _>>();
    let drawings = full.model.drawings.iter().zip(&geometry.model.drawings);
    for (drawing, (full, geometry)) in drawings.enumerate() {
        for (shown, (full, geometry)) in full.shows().iter().zip(geometry.shows()).enumerate() {
            let PmiTarget::Feature { feature } = &full.entity else {
                continue;
            };
            let name = names.get(feature).copied();
            if name.is_some() && name == geometry.entity.unresolved_text() {
                let entity = format!("/model/drawings/{drawing}/definition/shows/{shown}/entity");
                for document in &mut *outside {
                    *document.pointer_mut(&entity).expect("serialized drawing") = Value::Null;
                }
            }
        }
    }
}

/// Every neutral and codec-native finding over `ir`, as `check: message`.
fn findings(
    codec: &dyn Codec,
    bytes: &[u8],
    ir: &CadIr,
) -> Result<BTreeSet<String>, cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())?;
    let mut findings = validate_neutral(ir)?.findings;
    findings.extend(codec.validate_native(&ctx, ir, None)?);
    Ok(findings
        .into_iter()
        .map(|finding| format!("{:?}: {}", finding.check, finding.message))
        .collect())
}

const DEPTH_NOT_DELIVERED: &str = "decode/depth.not-delivered";

fn loss_codes(result: &DecodeResult) -> BTreeSet<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect()
}

/// The JSON pointer of the first place `left` and `right` differ.
fn first_difference(left: &Value, right: &Value) -> Option<String> {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            let keys = left.keys().chain(right.keys()).collect::<BTreeSet<_>>();
            keys.into_iter()
                .find_map(|key| match (left.get(key), right.get(key)) {
                    (Some(left), Some(right)) => {
                        first_difference(left, right).map(|path| format!("/{key}{path}"))
                    }
                    _ => Some(format!("/{key}")),
                })
        }
        (Value::Array(left), Value::Array(right)) => left
            .iter()
            .zip(right)
            .enumerate()
            .find_map(|(index, (left, right))| {
                first_difference(left, right).map(|path| format!("/{index}{path}"))
            })
            .or_else(|| {
                (left.len() != right.len()).then(|| format!("/{}", left.len().min(right.len())))
            }),
        _ => (left != right).then(String::new),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use cadmpeg_core::decode::{DecodeContext, DecodeDepth, View};
    use cadmpeg_core::text::{CodecId, NonBlankString};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::codec::{CodecBackend, Confidence, DecodeBody, Decoded, FormatId};
    use cadmpeg_ir::design::feature::{
        Feature, FeatureDefinition, FeatureOperation, OperationFamily,
    };
    use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
    use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, DrawingId, View as DrawingView};
    use cadmpeg_ir::examples::{directed_subd_sum, unit_cube};
    use cadmpeg_ir::pmi::PmiTarget;
    use cadmpeg_ir::references::InstanceTarget;
    use cadmpeg_ir::report::decode::DecodeTransfer;
    use cadmpeg_ir::report::loss::{LossKind, LossNote, LossTaxonomy};
    use cadmpeg_ir::{CadIr, ContainerSummary, SourceFidelity};

    use super::{
        assert_geometry_agrees_with_full, assert_geometry_agrees_with_full_omitting, DepthSummary,
    };

    /// A backend whose decode at each requested depth is scripted by the test.
    struct ScriptedCodec(fn(DecodeDepth) -> Decoded);

    impl CodecBackend for ScriptedCodec {
        const FORMAT: FormatId = cadmpeg_ir::format_id!("test");

        fn detect_impl(
            &self,
            _ctx: &DecodeContext<'_>,
            _prefix: View<'_>,
        ) -> Result<Confidence, CodecError> {
            Ok(Confidence::No)
        }

        fn inspect_impl(
            &self,
            _ctx: &DecodeContext<'_>,
            _root: View<'_>,
        ) -> Result<ContainerSummary, CodecError> {
            panic!("the depth harness does not inspect")
        }

        fn decode_impl(
            &self,
            ctx: &DecodeContext<'_>,
            _token: cadmpeg_ir::native::NativeToken,
            _root: View<'_>,
        ) -> Result<Decoded, CodecError> {
            Ok((self.0)(ctx.depth()))
        }
    }

    fn decoded(ir: CadIr, transfer: DecodeTransfer) -> Decoded {
        Decoded {
            ir,
            body: DecodeBody::new(transfer),
            source_fidelity: SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(
                &[],
            )),
        }
    }

    fn cube() -> CadIr {
        unit_cube().expect("valid unit cube fixture")
    }

    fn cube_with_parameter() -> CadIr {
        let mut ir = cube();
        let scope = ir.model.product_definitions[0].id.clone();
        ir.design.scopes.push(DesignScope {
            definition: scope.clone(),
            roots: Vec::new(),
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });
        ir.design.parameters.push(DesignParameter {
            id: ParameterId::mint("synthetic:test:parameter#depth").expect("valid parameter id"),
            scope,
            owner: None,
            position: None,
            name: NonBlankString::new("D1"),
            kind: None,
            unit: None,
            definition: ParameterDefinition::Unset,
            value: None,
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        });
        ir
    }

    /// Full decodes carry a design parameter; geometry decodes cut it.
    fn sound_cut(depth: DecodeDepth) -> Decoded {
        if depth < DecodeDepth::Design {
            decoded(cube(), DecodeTransfer::at(DecodeDepth::Geometry, true))
        } else {
            decoded(
                cube_with_parameter(),
                DecodeTransfer::at(cadmpeg_core::decode::DecodeDepth::Design, true),
            )
        }
    }

    fn inputs() -> [(&'static str, Vec<u8>); 1] {
        [("scripted", vec![1, 2, 3, 4])]
    }

    #[test]
    fn a_cut_that_omits_only_design_records_agrees() {
        assert_eq!(
            assert_geometry_agrees_with_full(&ScriptedCodec(sound_cut), &inputs()),
            DepthSummary {
                inputs: 1,
                cut: 1,
                refused: 0,
            }
        );
    }

    /// A geometry decode that states no label for the root definition.
    fn drops_a_label(depth: DecodeDepth) -> Decoded {
        let mut decoded = sound_cut(depth);
        if depth < DecodeDepth::Design {
            decoded.ir.model.product_definitions[0].label = None;
        } else {
            decoded.ir.model.product_definitions[0].label = Some("Cube".to_owned());
        }
        decoded
    }

    #[test]
    fn a_cut_that_leaves_out_what_its_omission_removes_agrees() {
        let summary = assert_geometry_agrees_with_full_omitting(
            &ScriptedCodec(drops_a_label),
            &inputs(),
            |_, _, full| {
                full["model"]["product_definitions"][0]
                    .as_object_mut()
                    .expect("serialized definition")
                    .remove("label");
            },
        );
        assert_eq!(summary.cut, 1);
    }

    #[test]
    #[should_panic(
        expected = "differ outside the design arenas at `/model/product_definitions/0/label"
    )]
    fn a_cut_that_leaves_out_more_than_its_omission_removes_diverges() {
        assert_geometry_agrees_with_full_omitting(
            &ScriptedCodec(drops_a_label),
            &inputs(),
            |_, _, _| {},
        );
    }

    #[test]
    #[should_panic(expected = "the documents differ outside the design arenas at `/geometry")]
    fn a_cut_that_changes_a_model_arena_diverges() {
        fn changes_geometry(depth: DecodeDepth) -> Decoded {
            if depth < DecodeDepth::Design {
                decoded(
                    directed_subd_sum().expect("valid subd fixture"),
                    DecodeTransfer::at(DecodeDepth::Geometry, true),
                )
            } else {
                sound_cut(depth)
            }
        }
        assert_geometry_agrees_with_full(&ScriptedCodec(changes_geometry), &inputs());
    }

    #[test]
    fn a_cut_that_charges_the_design_it_leaves_out_agrees() {
        fn charges_design(depth: DecodeDepth) -> Decoded {
            let mut decoded = sound_cut(depth);
            decoded
                .body
                .source_holds(cadmpeg_core::decode::ArenaClass::Design);
            decoded
        }
        assert_eq!(
            assert_geometry_agrees_with_full(&ScriptedCodec(charges_design), &inputs()).cut,
            1
        );
    }

    #[test]
    #[should_panic(expected = "charges `decode/depth.not-delivered` for a class")]
    fn a_cut_that_charges_a_design_the_source_does_not_hold_diverges() {
        fn charges_no_design(depth: DecodeDepth) -> Decoded {
            let mut decoded = decoded(cube(), DecodeTransfer::at(depth, true));
            decoded
                .body
                .source_holds(cadmpeg_core::decode::ArenaClass::Design);
            decoded
        }
        assert_geometry_agrees_with_full(&ScriptedCodec(charges_no_design), &inputs());
    }

    /// A full decode states that a view shows a feature; a geometry decode
    /// names `named`.
    fn shows(depth: DecodeDepth, named: &str) -> Decoded {
        let mut decoded = sound_cut(depth);
        let feature = FeatureId::mint("synthetic:design:feature#Box").expect("valid feature id");
        let entity = if depth < DecodeDepth::Design {
            PmiTarget::unresolved(
                CodecId::new("test").expect("valid codec id"),
                NonBlankString::new(named).expect("valid name"),
            )
        } else {
            decoded.ir.design.features.push(Feature {
                id: feature.clone(),
                name: None,
                suppressed: None,
                definition: FeatureDefinition {
                    operation: FeatureOperation::unresolved(OperationFamily::Extrude),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: Some(
                    "test:native:object#Box"
                        .try_into()
                        .expect("valid native record id"),
                ),
            });
            PmiTarget::Feature { feature }
        };
        decoded.ir.model.drawings.push(Drawing::new(
            DrawingId::mint("synthetic:test:drawing#View").expect("valid drawing id"),
            DrawingDefinition::View(Box::new(DrawingView {
                shows: vec![InstanceTarget::new(entity)],
                ..DrawingView::default()
            })),
        ));
        decoded
    }

    #[test]
    fn a_cut_that_names_the_feature_a_view_shows_agrees() {
        let codec = ScriptedCodec(|depth| shows(depth, "Box"));
        assert_geometry_agrees_with_full(&codec, &inputs());
    }

    #[test]
    #[should_panic(expected = "differ outside the design arenas at `/model/drawings/0")]
    fn a_cut_that_names_another_object_diverges() {
        let codec = ScriptedCodec(|depth| shows(depth, "Cylinder"));
        assert_geometry_agrees_with_full(&codec, &inputs());
    }

    #[test]
    #[should_panic(expected = "reports loss codes the full decode does not")]
    fn a_cut_that_adds_a_loss_diverges() {
        fn adds_a_loss(depth: DecodeDepth) -> Decoded {
            let mut decoded = sound_cut(depth);
            if depth < DecodeDepth::Design {
                decoded.body.losses.push(LossNote::new(
                    LossKind::shared(LossTaxonomy::TopologyNotTransferred),
                    "scripted",
                ));
            }
            decoded
        }
        assert_geometry_agrees_with_full(&ScriptedCodec(adds_a_loss), &inputs());
    }

    #[test]
    #[should_panic(expected = "a geometry request did not deliver the model class")]
    fn an_under_delivery_diverges() {
        fn delivers_container(depth: DecodeDepth) -> Decoded {
            if depth < DecodeDepth::Design {
                decoded(CadIr::empty(), DecodeTransfer::ContainerOnly {})
            } else {
                sound_cut(depth)
            }
        }
        assert_geometry_agrees_with_full(&ScriptedCodec(delivers_container), &inputs());
    }
}
