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
use std::io::{Cursor, Write};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::edit_dropped_note;
use cadmpeg_ir::codec::write::edits::{
    dropped_edits, dropped_records, replay_expressions, unwritten_edits, DesignEdit,
};
use cadmpeg_ir::codec::write::kept_source::admitted;
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::EntityKind;
use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, System, ZipWriter};

use super::{source_image_id, LABEL};
use crate::dialect::FORMAT;
use crate::loss::SolidcraftLossCode;
use crate::package::{Package, DOCUMENT_MEMBER, MARKER_MEMBER};

/// The member prefix of the model cache.
const CACHE_PREFIX: &str = "cache/";
/// The arena of the parameters.
const PARAMETERS: &str = "parameters";

fn refuse(reason: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(reason.into())
}

/// One edited parameter: its name and the expression to write.
struct Edit {
    name: String,
    expression: String,
}

/// The retained document with the edits that it takes.
pub(super) struct Patch {
    /// The patched file; `None` where the document holds no edit to write, so
    /// that the file is the source itself.
    pub(super) written: Option<Written>,
    /// What the patched file leaves out of the source.
    pub(super) losses: Vec<LossNote>,
    /// One loss for each kind of record whose edits the file does not hold.
    pub(super) dropped: Vec<LossNote>,
}

pub(super) struct Written {
    pub(super) bytes: Vec<u8>,
    /// How many parameter expressions the file states anew.
    pub(super) expressions: usize,
}

impl Patch {
    /// Why the patch does not write the document as it is.
    pub(super) fn declined(&self) -> String {
        self.dropped
            .iter()
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// The parameters whose expression differs from the baseline `before` and is
/// a field of the retained document, whose parameters are `records`, and the
/// other design edits.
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
        let name = base.name.as_ref().map(|name| name.as_str());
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

/// The losses of the edits that `ir` holds outside its design since `before`.
/// `SolidCraft` computes the geometry from the history, and the patch writes
/// no other record of the document.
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

/// Set each edit in the `params` records of `document`.
fn patch_params(document: &mut Value, edits: &[Edit]) -> Result<(), CodecError> {
    let params = document
        .get_mut("params")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| refuse("the retained document has no params list"))?;
    for edit in edits {
        let record = params
            .iter_mut()
            .find(|record| record.get("name").and_then(Value::as_str) == Some(&edit.name))
            .ok_or_else(|| {
                refuse(format!(
                    "parameter {} is not a record of the document's params list, so its \
                     expression has no field to write",
                    edit.name
                ))
            })?;
        record["expr"] = Value::String(edit.expression.clone());
    }
    Ok(())
}

fn options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .system(System::Unix)
}

fn json_error(error: &serde_json::Error) -> CodecError {
    CodecError::malformed(format_args!("SolidCraft document: {error}"))
}

fn zip_error(error: &zip::result::ZipError) -> CodecError {
    CodecError::malformed(format_args!("SolidCraft container: {error}"))
}

/// The retained document `image` with the edits of `ir` that it takes.
pub(super) fn patch(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    image: &[u8],
) -> Result<Patch, CodecError> {
    let arena = DecodeArena::new();
    ctx.with_arena(&arena, |ctx| {
        let root = ctx.open_input(image, "SolidCraft retained source image")?;
        let source = Source::open(ctx, root)?;
        let baseline = admitted(
            ctx,
            crate::decode::decode(ctx, root)?,
            <crate::SolidcraftCodec as CodecBackend>::FORMAT,
        )?;
        let records = source.document["params"].as_array();
        let records = records
            .into_iter()
            .flatten()
            .filter_map(|record| record.get("name").and_then(Value::as_str))
            .collect::<Vec<_>>();
        let (edits, dropped) = edits(ir, baseline.ir(), &records)?;
        let mut dropped = dropped_edits(LABEL, &dropped);
        dropped.extend(edited_elsewhere(ctx, ir, baseline.ir())?);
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

/// The document of a retained source file, and the file around it.
struct Source<'a> {
    document: Value,
    file: File<'a>,
}

enum File<'a> {
    Container(Package<'a>),
    Json(&'a [u8]),
}

impl<'a> Source<'a> {
    fn open(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, CodecError> {
        let image = root.window();
        let parse = |bytes: &[u8]| {
            cadmpeg_core::serde_erase::json::from_slice(bytes).map_err(|error| json_error(&error))
        };
        if image.starts_with(b"PK") {
            let package = Package::open(ctx, root)?;
            return Ok(Self {
                document: parse(package.member(ctx, DOCUMENT_MEMBER)?.window())?,
                file: File::Container(package),
            });
        }
        Ok(Self {
            document: parse(image.strip_prefix(BOM).unwrap_or(image))?,
            file: File::Json(image),
        })
    }

    /// The file with `edits` in its document.
    fn write(
        self,
        ctx: &DecodeContext<'a>,
        edits: &[Edit],
        losses: &mut Vec<LossNote>,
    ) -> Result<Vec<u8>, CodecError> {
        let Self { mut document, file } = self;
        patch_params(&mut document, edits)?;
        let package = match file {
            File::Container(package) => package,
            File::Json(image) => {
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
            }
        };
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let mut dropped = 0_usize;
        let mut put = |name: &str, method, bytes: &[u8]| -> Result<(), CodecError> {
            zip.start_file(name, options(method))
                .map_err(|error| zip_error(&error))?;
            zip.write_all(bytes)?;
            Ok(())
        };
        put(
            MARKER_MEMBER,
            CompressionMethod::Stored,
            package.member(ctx, MARKER_MEMBER)?.window(),
        )?;
        put(
            DOCUMENT_MEMBER,
            CompressionMethod::Deflated,
            &serde_json::to_vec(&document).map_err(|error| json_error(&error))?,
        )?;
        for name in package.roles().keys() {
            if name == MARKER_MEMBER || name == DOCUMENT_MEMBER {
                continue;
            }
            if name.starts_with(CACHE_PREFIX) {
                dropped += 1;
                continue;
            }
            put(
                name,
                CompressionMethod::Stored,
                package.member(ctx, name)?.window(),
            )?;
        }
        if dropped > 0 {
            losses.push(SolidcraftLossCode::ModelCacheStale.note(format!(
                "{dropped} model cache members were not written: the cache is keyed to the \
                 unedited document, and SolidCraft rebuilds it from the history"
            )));
        }
        Ok(zip
            .finish()
            .map_err(|error| zip_error(&error))?
            .into_inner())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_core::json;
    use cadmpeg_ir::codec::write::target::TargetRequest;
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::design::edit::{DependencyNode, Literal};
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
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
        ir.edit(&Strictness::default())
            .unwrap()
            .set_dimension(
                &width,
                Literal::Number {
                    value: FiniteReal::new(30.0).unwrap(),
                    unit: Unit(vec![UnitFactor {
                        symbol: UnitSymbol::Mm,
                        power: std::num::NonZeroI8::new(1).unwrap(),
                    }]),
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
}
