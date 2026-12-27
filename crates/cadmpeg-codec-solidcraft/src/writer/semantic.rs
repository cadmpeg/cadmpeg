// SPDX-License-Identifier: Apache-2.0
//! The edited-design write: the retained document patched with the typed
//! edits of the neutral model, then packed again.
//!
//! The patch writes one edit family, a parameter's expression. It decodes the
//! retained source image again for its baseline, and gives the baseline each
//! changed expression with the design editor. What the edited model states
//! neither as the baseline nor as that replay does is an edit that the patch
//! names and does not write. A model cache is keyed to the document it was
//! computed for, so a patched container is written without its `cache/`:
//! `SolidCraft` rebuilds it from the history.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::edit_dropped_note;
use cadmpeg_ir::codec::write::kept_source::admitted;
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_lower::edits::{
    dropped_edits, dropped_records, replay_expressions, unwritten_edits, DesignEdit,
};
use serde_json::Value;
use zip::CompressionMethod;

use super::LABEL;
use crate::decode::source_image_id;
use crate::dialect::FORMAT;
use crate::loss::SolidcraftLossCode;
use crate::package::{Package, DOCUMENT_MEMBER, MARKER_MEMBER};

const CACHE_PREFIX: &str = "cache/";
const PARAMETERS: &str = "parameters";
pub(crate) const NON_DESIGN_DIGEST: &str = "solidcraft_non_design_local_sha256";

pub(crate) fn non_design_digest_mut(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<cadmpeg_ir::hash::digest::Sha256Digest, CodecError> {
    let original = std::mem::replace(&mut ir.design, CadIr::empty().design);
    let result = cadmpeg_ir::hash::document_local_sha256(
        ctx,
        ir,
        ir.source.as_ref(),
        FORMAT,
        source_image_id().as_str(),
    );
    ir.design = original;
    let hex = result?;
    cadmpeg_ir::hash::digest::Sha256Digest::try_from(hex).map_err(|_| {
        CodecError::Malformed("the SolidCraft non-design digest is no SHA-256 digest".into())
    })
}

fn non_design_digest(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<cadmpeg_ir::hash::digest::Sha256Digest, CodecError> {
    let mut blank = ir.clone();
    non_design_digest_mut(ctx, &mut blank)
}

fn refuse(reason: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(reason.into())
}

struct Edit {
    name: String,
    expression: String,
}

pub(super) struct Patch {
    pub(super) written: Option<Written>,
    pub(super) losses: Vec<LossNote>,
    pub(super) dropped: Vec<LossNote>,
}

pub(super) struct Written {
    pub(super) bytes: Vec<u8>,
    pub(super) expressions: usize,
}

impl Patch {
    pub(super) fn declined(&self) -> String {
        self.dropped
            .iter()
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    }
}

fn edits(
    ir: &CadIr,
    before: &CadIr,
    records: &[&str],
) -> Result<(Vec<Edit>, Vec<DesignEdit>), CodecError> {
    let original = before
        .design
        .parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect::<BTreeMap<_, _>>();
    let mut edits = BTreeMap::new();
    let mut expressions = Vec::new();
    let mut refused = Vec::new();
    for parameter in &ir.design.parameters {
        let Some(base) = original.get(&parameter.id) else {
            continue;
        };
        let ParameterDefinition::Expression(expression) = &parameter.definition else {
            continue;
        };
        if parameter.definition == base.definition {
            continue;
        }
        let name = base.name.as_ref().map(NonBlankString::as_str);
        let text = match name.filter(|name| records.contains(name)) {
            Some(name) => super::expression_text(before, parameter).map(|expression| Edit {
                name: name.to_owned(),
                expression,
            }),
            None => Err(refuse(
                "it is not a record of the document's params list, so its expression has no \
                 field to write",
            )),
        };
        match text {
            Ok(edit) => {
                edits.insert(parameter.id.clone(), edit);
                expressions.push((parameter.id.clone(), expression.clone()));
            }
            Err(error) => refused.push(DesignEdit::refused(
                PARAMETERS,
                parameter.id.as_str(),
                "",
                error.to_string(),
            )),
        }
    }
    let mut replayed = before.clone();
    for (parameter, error) in replay_expressions(&mut replayed, expressions)? {
        edits.remove(&parameter);
        let why = error.to_string();
        refused.push(DesignEdit::refused(PARAMETERS, parameter.as_str(), "", why));
    }
    let mut dropped = unwritten_edits(&ir.design, &before.design, &replayed.design)?;
    dropped.retain(|edit| !refused.iter().any(|refused| edit.is_part_of(refused)));
    dropped.append(&mut refused);
    Ok((edits.into_values().collect(), dropped))
}

fn edited_elsewhere(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    before: &CadIr,
) -> Result<Vec<LossNote>, CodecError> {
    let digest = |ir: &CadIr| {
        cadmpeg_ir::hash::document_local_sha256(
            ctx,
            ir,
            ir.source.as_ref(),
            FORMAT,
            source_image_id().as_str(),
        )
    };
    let mut edited = ir.clone();
    edited.design.clone_from(&before.design);
    if digest(&edited)? == digest(before)? {
        return Ok(Vec::new());
    }
    let losses = dropped_records(
        LABEL,
        "keeps these records as the source file stores them",
        before,
        &edited,
    );
    Ok(if losses.is_empty() {
        vec![edit_dropped_note(
            EntityKind::DesignFeature,
            "the SolidCraft write keeps the source file without the edits of the document \
             outside its records",
        )]
    } else {
        losses
    })
}

fn patch_params(document: &mut Value, edits: &[Edit]) -> Result<(), CodecError> {
    let params = document
        .get_mut("params")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| refuse("the retained document has no params list"))?;
    let mut pending: BTreeMap<_, _> = edits
        .iter()
        .map(|edit| (edit.name.as_str(), &edit.expression))
        .collect();
    for record in params {
        let name = record.get("name").and_then(Value::as_str);
        if let Some(expression) = name.and_then(|name| pending.remove(name)) {
            record["expr"] = Value::String(expression.clone());
        }
    }
    match pending.keys().next() {
        None => Ok(()),
        Some(name) => Err(refuse(format!(
            "parameter {name} is not a record of the document's params list, so its expression \
             has no field to write"
        ))),
    }
}

fn json_error(error: &serde_json::Error) -> CodecError {
    CodecError::malformed(format_args!("SolidCraft document: {error}"))
}

pub(super) fn patch(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    fidelity: Option<&cadmpeg_ir::SourceFidelity>,
    image: &[u8],
) -> Result<Patch, CodecError> {
    let arena = DecodeArena::new();
    ctx.with_arena(&arena, |ctx| {
        let root = ctx.open_input(image, "SolidCraft retained source image")?;
        let source = Source::open(ctx, root)?;
        let expected = fidelity.and_then(|f| f.codec_digests.get(NON_DESIGN_DIGEST));
        let non_design_unchanged = match expected {
            Some(expected) => non_design_digest(ctx, ir)? == *expected,
            None => false,
        };
        let records = source.document["params"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|record| record.get("name").and_then(Value::as_str))
            .collect::<Vec<_>>();
        let (edits, dropped) = if let (true, Some(object), Some((_, version))) = (
            non_design_unchanged,
            source.document.as_object(),
            source
                .document
                .get("format")
                .and_then(Value::as_str)
                .and_then(crate::document::design_version),
        ) {
            let mut baseline = CadIr::empty();
            baseline.source.clone_from(&ir.source);
            // discarded-value: only baseline.design parameters are read by edits()
            let _ = crate::history::decode(
                ctx,
                object,
                version,
                &BTreeMap::new(),
                &BTreeMap::new(),
                &mut baseline,
                &mut Vec::new(),
            )?;
            let (edits, dropped) = edits(ir, &baseline, &records)?;
            (edits, dropped_edits(LABEL, &dropped))
        } else {
            let baseline = admitted(
                ctx,
                crate::decode::decode(ctx, root)?,
                <crate::SolidcraftCodec as CodecBackend>::FORMAT,
            )?;
            let (edits, dropped) = edits(ir, baseline.ir(), &records)?;
            let mut dropped = dropped_edits(LABEL, &dropped);
            dropped.extend(edited_elsewhere(ctx, ir, baseline.ir())?);
            (edits, dropped)
        };
        let mut losses = Vec::new();
        let written = if edits.is_empty() {
            None
        } else {
            Some(Written {
                bytes: source.write(ctx, &edits, &mut losses)?,
                expressions: edits.len(),
            })
        };
        Ok(Patch {
            written,
            losses,
            dropped,
        })
    })
}

const BOM: &[u8] = &[0xef, 0xbb, 0xbf];

struct Source<'a> {
    document: Value,
    image: &'a [u8],
    package: Option<Package<'a>>,
}

impl<'a> Source<'a> {
    fn open(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, CodecError> {
        let image = root.window();
        let parse = |bytes: &[u8]| {
            cadmpeg_core::serde_erase::json::from_slice(bytes).map_err(|error| json_error(&error))
        };
        let package = crate::detect::is_container(image)
            .then(|| Package::open(ctx, root))
            .transpose()?;
        let document = match &package {
            Some(package) => parse(package.member(ctx, DOCUMENT_MEMBER)?.window())?,
            None => parse(image.strip_prefix(BOM).unwrap_or(image))?,
        };
        Ok(Self {
            document,
            image,
            package,
        })
    }

    fn write(
        self,
        ctx: &DecodeContext<'a>,
        edits: &[Edit],
        losses: &mut Vec<LossNote>,
    ) -> Result<Vec<u8>, CodecError> {
        let Self {
            mut document,
            image,
            package,
        } = self;
        patch_params(&mut document, edits)?;
        let Some(package) = package else {
            let mut out = Vec::new();
            if image.starts_with(BOM) {
                out.extend_from_slice(BOM);
            }
            serde_json::to_writer_pretty(&mut out, &document)
                .map_err(|error| json_error(&error))?;
            if image.ends_with(b"\n") {
                out.push(b'\n');
            }
            return Ok(out);
        };
        let others = package
            .roles()
            .keys()
            .filter(|name| *name != MARKER_MEMBER && *name != DOCUMENT_MEMBER);
        let (cache, others): (Vec<_>, Vec<_>) =
            others.partition(|name| name.starts_with(CACHE_PREFIX));
        let (provenance, kept): (Vec<_>, Vec<_>) = others
            .into_iter()
            .partition(|name| name.starts_with("provenance/"));
        if !cache.is_empty() {
            losses.push(SolidcraftLossCode::ModelCacheStale.note(format!(
                "{} model cache members were not written: the cache is keyed to the unedited \
                 document, and SolidCraft rebuilds it from the history",
                cache.len()
            )));
        }
        if !provenance.is_empty() {
            losses.push(SolidcraftLossCode::ProvenanceStale.note(format!(
                "{} provenance log member(s) were dropped because the patched document no longer \
                 matches the signed save log",
                provenance.len()
            )));
        }
        let members = kept.into_iter().map(|name| {
            let member = package.member(ctx, name)?;
            Ok((name.as_str(), CompressionMethod::Stored, member.window()))
        });
        let marker = package.member(ctx, MARKER_MEMBER)?;
        super::container(marker.window(), &document, members)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_check::edit::Editor;
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_core::json;
    use cadmpeg_ir::changes::Literal;
    use cadmpeg_ir::codec::write::target::TargetRequest;
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Unit, UnitSymbol};
    use cadmpeg_ir::queries::history::DependencyNode;
    use cadmpeg_ir::report::strictness::Strictness;
    use cadmpeg_ir::scalar::FiniteReal;

    fn rectangle() -> serde_json::Value {
        json!({
            "format":"solidcraft/87", "name":"Rectangle", "units":"mm",
            "params":[{"name":"w","expr":"20 mm","unit":"mm","model":false},
                      {"name":"h","expr":"10 mm","unit":"mm","model":false},
                      {"name":"d","expr":"2 * w + 5 mm","unit":"mm","model":false}],
            "features":[
                {"id":1,"name":"Sketch","type":"sketch","plane":{"type":"origin","name":"XY"},
                 "sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},
                     {"id":"p1","pos":[0.0,0.0]}, {"id":"p2","pos":[20.0,0.0]},
                     {"id":"p3","pos":[20.0,10.0]}, {"id":"p4","pos":[0.0,10.0]}],
                     "curves":[{"id":"l1","type":"line","a":1,"b":2},
                         {"id":"l2","type":"line","a":2,"b":3},
                         {"id":"l3","type":"line","a":3,"b":4},
                         {"id":"l4","type":"line","a":4,"b":1}],
                     "constraints":[{"id":"k1","type":"coincident","p":0,"q":1},
                         {"id":"k2","type":"horizontal","l":0},{"id":"k3","type":"vertical","l":1},
                         {"id":"k4","type":"horizontal","l":2},{"id":"k5","type":"vertical","l":3},
                         {"id":"k6","type":"distance_x","p":1,"q":2,"value":20.0,"param":"w"},
                         {"id":"k7","type":"distance_y","p":2,"q":3,"value":10.0,"param":"h"}]}},
                {"id":2,"name":"Extrude1","type":"extrude","sketch":1,"profiles":{"type":"all"},
                 "extent":{"distance":"d","direction":"positive"},"operation":"new_body"}
            ]
        })
    }

    fn design_options() -> DecodeOptions {
        DecodeOptions {
            demand: DecodeDepth::Design.into(),
            ..DecodeOptions::default()
        }
    }

    #[test]
    fn a_parameter_edit_marks_dependents_stale_and_patches_the_container() {
        let source = crate::test_support::container(
            &rectangle(),
            &[
                ("notes.txt", b"sentinel\n"),
                ("cache/model.json", br#"{"document":"stale"}"#),
            ],
        );
        let (mut ir, _, fidelity) = crate::SolidcraftCodec
            .decode(&mut Cursor::new(&source), &design_options())
            .unwrap()
            .into_parts();
        assert!(
            ir.design
                .sketches
                .iter()
                .all(|sketch| sketch.solve.status == EvaluationStatus::Current),
            "sketch solve starts current"
        );
        assert!(
            ir.design.scopes.iter().any(|scope| {
                scope
                    .current
                    .iter()
                    .any(|state| state.status == EvaluationStatus::Current)
            }),
            "a current state starts current"
        );
        let width = ir
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "w")
            })
            .unwrap()
            .id
            .clone();
        let depth = ir
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "d")
            })
            .unwrap()
            .id
            .clone();
        Editor::new(&mut ir, &Strictness::default())
            .unwrap()
            .set_dimension(
                &width,
                Literal::Number {
                    value: FiniteReal::new(30.0).unwrap(),
                    unit: Unit::from(UnitSymbol::Mm),
                },
            )
            .unwrap();
        assert!(
            ir.design
                .sketches
                .iter()
                .any(|sketch| sketch.solve.status == EvaluationStatus::Stale),
            "the sketch solve is stale"
        );
        assert!(
            ir.design.scopes.iter().any(|scope| {
                scope
                    .current
                    .iter()
                    .any(|state| state.status == EvaluationStatus::Stale)
            }),
            "a current state is stale"
        );
        let driven = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id == depth)
            .unwrap();
        assert_eq!(
            driven.value,
            Some(ParameterValue::Number(FiniteReal::new(65.0).unwrap()))
        );
        let sketch = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Sketch"))
            .unwrap()
            .id
            .clone();
        let extrude = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Extrude1"))
            .unwrap()
            .id
            .clone();
        let impact = ir
            .design_dependencies()
            .unwrap()
            .dependents([DependencyNode::Parameter(width)]);
        assert!(impact.features.contains(&sketch));
        assert!(impact.features.contains(&extrude));
        let plan = crate::test_support::encoder()
            .plan(EncodeInput::new(&ir, Some(&fidelity)).with_target(TargetRequest::Inherit))
            .unwrap();
        assert!(
            plan.report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string().ends_with("cache.model-stale")),
            "{:?}",
            plan.report().losses
        );
        let mut out = Vec::new();
        plan.write_to(&mut out).unwrap();
        let members = crate::test_support::members(&out);
        assert!(members
            .iter()
            .any(|(name, bytes)| name == "notes.txt" && bytes == b"sentinel\n"));
        assert!(members.iter().all(|(name, _)| !name.starts_with("cache/")));
        let document = members
            .iter()
            .find(|(name, _)| name == "document.json")
            .unwrap();
        let document: serde_json::Value =
            cadmpeg_core::serde_erase::json::from_slice(&document.1).unwrap();
        let expression = |name: &str| {
            document["params"]
                .as_array()
                .unwrap()
                .iter()
                .find(|parameter| parameter["name"] == name)
                .unwrap()["expr"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(expression("w"), "30 mm");
        assert_eq!(expression("d"), "2 * w + 5 mm");
    }

    #[test]
    fn patching_drops_provenance_log_with_a_loss() {
        let source = crate::test_support::container(
            &rectangle(),
            &[("provenance/log.cbor", b"\xa1\x61k\x01")],
        );
        let (mut ir, _, fidelity) = crate::SolidcraftCodec
            .decode(&mut Cursor::new(&source), &design_options())
            .unwrap()
            .into_parts();
        let width = ir
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "w")
            })
            .unwrap()
            .id
            .clone();
        Editor::new(&mut ir, &Strictness::default())
            .unwrap()
            .set_dimension(
                &width,
                Literal::Number {
                    value: FiniteReal::new(25.0).unwrap(),
                    unit: Unit::from(UnitSymbol::Mm),
                },
            )
            .unwrap();
        let plan = crate::test_support::encoder()
            .plan(EncodeInput::new(&ir, Some(&fidelity)).with_target(TargetRequest::Inherit))
            .unwrap();
        let losses = &plan.report().losses;
        assert!(
            losses
                .iter()
                .any(|loss| loss.code == crate::loss::SolidcraftLossCode::ProvenanceStale.kind()),
            "{losses:?}"
        );
        let mut out = Vec::new();
        plan.write_to(&mut out).unwrap();
        let members = crate::test_support::members(&out);
        assert!(
            members
                .iter()
                .all(|(name, _)| name != "provenance/log.cbor"),
            "stale provenance/log.cbor was kept"
        );
    }

    #[test]
    fn codec_digests_skips_full_redecode_and_still_catches_non_parameter_edits() {
        let source = crate::test_support::container(&rectangle(), &[("notes.txt", b"sentinel\n")]);
        let (mut ir, _, fidelity) = crate::SolidcraftCodec
            .decode(&mut Cursor::new(&source), &design_options())
            .unwrap()
            .into_parts();
        assert!(
            fidelity
                .codec_digests
                .contains_key(super::NON_DESIGN_DIGEST),
            "missing {}: {:?}",
            super::NON_DESIGN_DIGEST,
            fidelity.codec_digests
        );
        let width = ir
            .design
            .parameters
            .iter()
            .find(|p| p.name.as_ref().is_some_and(|n| n.as_str() == "w"))
            .unwrap()
            .id
            .clone();
        Editor::new(&mut ir, &Strictness::default())
            .unwrap()
            .set_dimension(
                &width,
                Literal::Number {
                    value: FiniteReal::new(35.0).unwrap(),
                    unit: Unit::from(UnitSymbol::Mm),
                },
            )
            .unwrap();
        let clean = crate::test_support::encoder()
            .plan(EncodeInput::new(&ir, Some(&fidelity)).with_target(TargetRequest::Inherit))
            .unwrap();
        let mut out = Vec::new();
        let report = clean.write_to(&mut out).unwrap();
        assert!(
            crate::test_support::members(&out)
                .iter()
                .any(|(name, _)| name == "notes.txt"),
            "parameter-only edit did not preserve notes.txt via patch path"
        );
        assert!(
            report
                .losses
                .iter()
                .all(|l| l.code.to_string() != "export/source.dropped"),
            "unexpected source.dropped on parameter-only edit: {:?}",
            report.losses
        );

        let mut edited = ir.clone();
        edited
            .geometry
            .points
            .push(cadmpeg_ir::topology::Point::new(
                "test:model:point#extra".try_into().unwrap(),
                cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0))
                    .unwrap(),
                None,
            ));
        let dirty = crate::test_support::encoder()
            .plan(EncodeInput::new(&edited, Some(&fidelity)).with_target(TargetRequest::Inherit))
            .unwrap();
        assert!(
            dirty
                .report()
                .losses
                .iter()
                .any(|l| l.code.to_string() == "export/source.dropped")
                && dirty
                    .report()
                    .losses
                    .iter()
                    .any(|l| l.code.to_string() == "export/arena.omitted"
                        && l.message.contains("points")),
            "non-parameter edit was missed: {:?}",
            dirty.report().losses
        );
    }
}
