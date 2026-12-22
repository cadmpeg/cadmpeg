// SPDX-License-Identifier: Apache-2.0
//! The patch of a retained part from `design`: the edits of the document's
//! design records against the decode of its retained source, each written
//! into the stored records that carry it.
//!
//! [`patch`] finds every difference between the two designs. One of the
//! [`Edit`] kinds is written into the native records; a difference that an
//! edit derives is no edit of its own; every other difference is named as
//! dropped. The native records are the document's, so an edit of a native
//! record is written where no design edit writes the same field.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::edit_dropped_note;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::EditError;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchEntityId, SpatialSketchEntityId};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::document::{ArenaName, CadIr};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::schema::EntityKind;

use super::RetainedImage;
use crate::design_read::DesignRead;
use crate::native::SldprtNative;

mod carriers;
mod configurations;
mod difference;
mod reversal;
mod sketches;
mod text;

pub(crate) use carriers::FeatureInputRename;
pub(crate) use difference::Expected;

/// An edit of a design record that the stored records carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Edit {
    /// The expression of a parameter.
    Parameter(ParameterId),
    /// The name of a feature.
    FeatureName(FeatureId),
    /// The stated suppression of a feature.
    Suppressed(FeatureId),
    /// The reversal of an extrusion, cleared.
    ExtrudeReversed(FeatureId),
    /// The curve of a planar sketch entity.
    EntityGeometry(SketchEntityId),
    /// The curve of a spatial sketch entity.
    SpatialEntityGeometry(SpatialSketchEntityId),
    /// The name of a configuration.
    ConfigurationName(ConfigurationId),
    /// The value of a parameter in a configuration.
    ConfigurationValue(ConfigurationId, ParameterId),
    /// The active configuration of a scope.
    ActiveConfiguration(ProductDefinitionId),
}

/// A record whose written edit the stored state of a configuration does not
/// show, with that configuration; `None` is the active one.
pub(crate) type ShapingEdit = (Option<ConfigurationId>, String);

/// A document as the semantic writer writes it onto its retained source.
pub(crate) struct Patch {
    /// The document.
    pub(crate) ir: CadIr,
    /// What the decode of its source read of the design, each written edit
    /// applied.
    pub(crate) read: DesignRead,
    /// The document's native records with each written edit applied.
    pub(crate) native: Option<SldprtNative>,
    /// The serialized object names to rewrite.
    pub(crate) renames: Vec<FeatureInputRename>,
    /// The parameters whose value the write changes.
    pub(crate) values: HashSet<ParameterId>,
    /// Whether the document XML takes the name of the active configuration.
    pub(crate) active_configuration: bool,
    /// The written edits that no stored state shows.
    pub(crate) shaped: Vec<ShapingEdit>,
    /// The design the written part reads back as, where an edit is written.
    pub(crate) expected: Option<Expected>,
    /// The edits that the output keeps as stored, and what else the writing
    /// of the edits reports.
    pub(crate) losses: Vec<LossNote>,
}

impl Patch {
    /// Whether the output keeps every design edit of the document as stored.
    pub(crate) fn keeps_stored(&self) -> bool {
        self.expected.is_none() && !self.losses.is_empty()
    }
}

/// The design edits of `ir` against the decode of `image`, its retained
/// source, written into the document's native records.
pub(crate) fn patch(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    image: &RetainedImage<'_>,
) -> Result<Patch, CodecError> {
    let source = image.baseline(ctx, token)?;
    let stored = source.comparison(ctx)?.ir();
    let source = source.read.clone();
    let native = native_records(ctx, token, ir)?;
    let written = ir.clone();
    if ir.design == stored.design {
        return Ok(Patch {
            ir: written,
            read: source,
            native,
            renames: Vec::new(),
            values: HashSet::new(),
            active_configuration: false,
            shaped: Vec::new(),
            expected: None,
            losses: Vec::new(),
        });
    }
    let held = native.is_some();
    let replayed = stored.clone();
    let mut patcher = Patcher {
        ctx,
        token,
        read: ir,
        stored,
        image,
        source,
        native: native.unwrap_or_default(),
        written,
        replayed,
        edits: Vec::new(),
        refused: Vec::new(),
        renames: Vec::new(),
        values: HashSet::new(),
        shaped: Vec::new(),
        losses: Vec::new(),
    };
    if held {
        patcher.parameters()?;
        patcher.features()?;
        patcher.configurations()?;
        // A sketch edit can move the rest of its lane, so it is the last.
        patcher.sketches()?;
    }
    patcher.finish(held)
}

/// The document written without a decode of its source: with its native
/// records, or with none where it is `synthesized`.
pub(crate) fn unpatched(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    synthesized: bool,
) -> Result<Patch, CodecError> {
    let mut written = ir.clone();
    if synthesized {
        written.native.own_remove(token);
    }
    let native = native_records(ctx, token, &written)?;
    Ok(Patch {
        ir: written,
        read: DesignRead::default(),
        native,
        renames: Vec::new(),
        values: HashSet::new(),
        active_configuration: false,
        shaped: Vec::new(),
        expected: None,
        losses: Vec::new(),
    })
}

/// The native records of `ir`.
fn native_records(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
) -> Result<Option<SldprtNative>, CodecError> {
    ir.native
        .own(token)
        .map(|namespace| SldprtNative::load_in(ctx, namespace, ir.tolerances.linear))
        .transpose()
        .map_err(CodecError::from)
}

/// Why the stored records do not carry an edit, or the limit that stops the
/// write.
#[derive(Clone)]
pub(super) enum Unwritable {
    Edit(String),
    Session(ResourceLimit),
}

impl From<String> for Unwritable {
    fn from(why: String) -> Self {
        Self::Edit(why)
    }
}

impl From<&str> for Unwritable {
    fn from(why: &str) -> Self {
        Self::Edit(why.to_owned())
    }
}

impl From<CodecError> for Unwritable {
    fn from(error: CodecError) -> Self {
        match error {
            CodecError::ResourceLimit(limit) => Self::Session(limit),
            error => Self::Edit(error.to_string()),
        }
    }
}

impl From<EditError> for Unwritable {
    fn from(error: EditError) -> Self {
        match error {
            EditError::ResourceLimit(limit) => Self::Session(limit),
            error => Self::Edit(error.to_string()),
        }
    }
}

pub(super) struct Patcher<'a> {
    ctx: &'a DecodeContext<'a>,
    token: NativeToken,
    /// The document of the write.
    read: &'a CadIr,
    /// The decode of its retained source.
    stored: &'a CadIr,
    image: &'a RetainedImage<'a>,
    /// What the decode of the source read, with each written edit applied.
    source: DesignRead,
    native: SldprtNative,
    written: CadIr,
    /// `stored` with each written edit applied, and what it derives.
    replayed: CadIr,
    edits: Vec<Edit>,
    /// The path of each edit that is not written, with why.
    refused: Vec<(String, String)>,
    renames: Vec<FeatureInputRename>,
    values: HashSet<ParameterId>,
    shaped: Vec<ShapingEdit>,
    losses: Vec<LossNote>,
}

impl Patcher<'_> {
    /// Records `edit` as written, or the edit at `path` as one the output
    /// keeps as stored.
    fn settle(
        &mut self,
        edit: Edit,
        path: String,
        written: Result<(), Unwritable>,
    ) -> Result<(), CodecError> {
        match written {
            Ok(()) => self.edits.push(edit),
            Err(Unwritable::Edit(why)) => self.refused.push((path, why)),
            Err(Unwritable::Session(limit)) => return Err(limit.into()),
        }
        Ok(())
    }

    /// The parameters whose definition differs, then the stored value of
    /// each parameter that those definitions change.
    fn parameters(&mut self) -> Result<(), CodecError> {
        let read = self.read;
        let stored = self
            .stored
            .design
            .parameters
            .iter()
            .map(|parameter| (&parameter.id, parameter))
            .collect::<HashMap<_, _>>();
        let mut edits = Vec::new();
        for parameter in &read.design.parameters {
            let Some(before) = stored.get(&parameter.id).copied() else {
                continue;
            };
            let Some(definition) = defined(parameter, before) else {
                continue;
            };
            match self.parameter_text(before, &definition) {
                Ok(text) => edits.push((&parameter.id, definition, text)),
                Err(why) => self.settle(
                    Edit::Parameter(parameter.id.clone()),
                    format!("design.parameters[{}]", parameter.id),
                    Err(why),
                )?,
            }
        }
        let mut texts = HashMap::new();
        let mut replayed = std::mem::replace(&mut self.replayed, CadIr::empty());
        let mut editor = (!edits.is_empty())
            .then(|| replayed.edit(&Strictness::default()))
            .transpose()
            .map_err(CodecError::malformed)?;
        for (id, definition, text) in edits {
            let written = editor.as_mut().map_or(Ok(()), |editor| {
                editor
                    .set_parameter_expression(id, definition)
                    .map_err(Unwritable::from)
            });
            if written.is_ok() {
                texts.insert(id.clone(), text);
            }
            self.settle(
                Edit::Parameter(id.clone()),
                format!("design.parameters[{id}]"),
                written,
            )?;
        }
        drop(editor);
        self.replayed = replayed;
        let changed = self
            .replayed
            .design
            .parameters
            .iter()
            .filter(|parameter| {
                texts.contains_key(&parameter.id)
                    || stored
                        .get(&parameter.id)
                        .is_some_and(|before| before.value != parameter.value)
            })
            .cloned()
            .collect::<Vec<_>>();
        for parameter in &changed {
            let Some(before) = stored.get(&parameter.id).copied() else {
                continue;
            };
            let text = texts.get(&parameter.id).cloned().flatten();
            self.write_parameter(before, parameter, text)?;
        }
        let driven = changed
            .iter()
            .filter(|parameter| parameter.value.is_none())
            .collect::<Vec<_>>();
        if !driven.is_empty() {
            self.write_driven(&driven)?;
        }
        let valued = changed.iter().any(|parameter| {
            stored
                .get(&parameter.id)
                .is_some_and(|before| before.value != parameter.value)
        });
        if valued {
            let edited = self.edits.iter().filter_map(|edit| match edit {
                Edit::Parameter(id) => Some((None, id.as_str().to_owned())),
                _ => None,
            });
            self.shaped.extend(edited);
        }
        Ok(())
    }

    /// The names, stated suppressions and cleared reversals that differ.
    fn features(&mut self) -> Result<(), CodecError> {
        let (read, stored) = (self.read, self.stored);
        let before = stored
            .design
            .features
            .iter()
            .enumerate()
            .map(|(at, feature)| (&feature.id, (at, feature)))
            .collect::<HashMap<_, _>>();
        for feature in &read.design.features {
            let Some((at, before)) = before.get(&feature.id).copied() else {
                continue;
            };
            let path = |field: &str| format!("design.features[{}].{field}", feature.id);
            if feature.name != before.name {
                let written = self.write_feature_name(before, feature.name.as_deref());
                if written.is_ok() {
                    self.replayed.design.features[at]
                        .name
                        .clone_from(&feature.name);
                }
                self.settle(Edit::FeatureName(feature.id.clone()), path("name"), written)?;
            }
            if feature.suppressed != before.suppressed {
                let written = match &feature.suppressed {
                    Some(Dimension::Literal(flag)) => self.write_suppressed(before, *flag),
                    _ => Err("the stored record states a literal suppression".into()),
                };
                if written.is_ok() {
                    self.replayed.design.features[at]
                        .suppressed
                        .clone_from(&feature.suppressed);
                    self.shaped.push((None, feature.id.as_str().to_owned()));
                }
                self.settle(
                    Edit::Suppressed(feature.id.clone()),
                    path("suppressed"),
                    written,
                )?;
            }
            let FeatureOperation::Extrude(extrude) = &before.definition.operation else {
                continue;
            };
            let FeatureOperation::Extrude(edited) = &feature.definition.operation else {
                continue;
            };
            if reversal(before, extrude.direction.as_ref()) == Some(true)
                && reversal(feature, edited.direction.as_ref()) == Some(false)
            {
                let cut = matches!(
                    extrude.output.boolean,
                    Some(Boolean::Apply {
                        op: BooleanOp::Cut,
                        ..
                    })
                );
                let written =
                    if cut {
                        Err("the side of a cut rests on the stored face around its opening and its \
                         stored travel as well as its flag, and the writer rewrites neither"
                        .into())
                    } else {
                        self.clear_reversal(before)
                    };
                if written.is_ok() {
                    if let FeatureOperation::Extrude(extrude) =
                        &mut self.replayed.design.features[at].definition.operation
                    {
                        extrude.direction.clone_from(&edited.direction);
                    }
                    for configuration in &mut self.replayed.design.configurations {
                        let own = configuration.overrides.features.get_mut(&feature.id);
                        let own = own.and_then(|own| own.definition.as_mut());
                        if let Some(FeatureOperation::Extrude(extrude)) =
                            own.map(|definition| &mut definition.operation)
                        {
                            extrude.direction.clone_from(&edited.direction);
                        }
                    }
                    self.shaped.push((None, feature.id.as_str().to_owned()));
                }
                self.settle(
                    Edit::ExtrudeReversed(feature.id.clone()),
                    path("definition.operation.value.direction"),
                    written,
                )?;
            }
        }
        Ok(())
    }

    /// The patched document with every difference accounted for.
    fn finish(mut self, held: bool) -> Result<Patch, CodecError> {
        let read = difference::json(&self.read.design)?;
        let before = difference::json(&self.stored.design)?;
        let replayed = difference::json(&self.replayed.design)?;
        let refused = std::mem::take(&mut self.refused);
        let mut dropped = difference::residue(difference::DOCUMENT, &read, &before, &replayed)
            .into_iter()
            .filter(|(path, _)| !refused.iter().any(|(edit, _)| path.starts_with(edit)))
            .collect::<Vec<_>>();
        dropped.extend(refused.into_iter().map(|(path, why)| (path, Some(why))));
        dropped.sort();
        self.losses.extend(dropped_losses(&dropped));
        let expected = (!self.edits.is_empty()).then(|| {
            let rewritten = self.read.geometry != self.stored.geometry
                || self.read.native.own(self.token) != self.stored.native.own(self.token)
                || self
                    .edits
                    .iter()
                    .any(|edit| matches!(edit, Edit::ActiveConfiguration(_)));
            Expected::new(&before, &replayed, &self.edits, !rewritten)
        });
        self.mark_stale();
        let active_configuration = self.edits.iter().any(|edit| match edit {
            Edit::ActiveConfiguration(_) => true,
            Edit::ConfigurationName(id) => self
                .source
                .configurations
                .iter()
                .any(|configuration| configuration.active && configuration.id == *id),
            _ => false,
        });
        Ok(Patch {
            ir: self.written,
            read: self.source,
            native: held.then_some(self.native),
            renames: self.renames,
            values: self.values,
            active_configuration,
            shaped: self.shaped,
            expected,
            losses: self.losses,
        })
    }

    /// States `Stale` in the written document for each state that the written
    /// edits make so.
    fn mark_stale(&mut self) {
        let design = &self.replayed.design;
        let stale = design
            .evaluations
            .iter()
            .filter(|evaluation| evaluation.status == EvaluationStatus::Stale)
            .map(|evaluation| &evaluation.id)
            .collect::<HashSet<_>>();
        for evaluation in &mut self.written.design.evaluations {
            if stale.contains(&evaluation.id) && evaluation.status == EvaluationStatus::Current {
                evaluation.status = EvaluationStatus::Stale;
            }
        }
        for scope in &mut self.written.design.scopes {
            let Some(replayed) = design
                .scopes
                .iter()
                .find(|candidate| candidate.definition == scope.definition)
            else {
                continue;
            };
            for current in &mut scope.current {
                if current.status == EvaluationStatus::Current
                    && replayed.current.iter().any(|candidate| {
                        candidate.at == current.at && candidate.status == EvaluationStatus::Stale
                    })
                {
                    current.status = EvaluationStatus::Stale;
                }
            }
        }
    }
}

/// The expression that defines `parameter`, where `before` has another
/// definition.
fn defined(parameter: &DesignParameter, before: &DesignParameter) -> Option<Expression> {
    match &parameter.definition {
        ParameterDefinition::Expression(expression)
            if parameter.definition != before.definition =>
        {
            Some(expression.clone())
        }
        _ => None,
    }
}

/// The stated reversal of the extrusion `feature` along its profile normal.
fn reversal(feature: &Feature, direction: Option<&ExtrudeDirection>) -> Option<bool> {
    match direction {
        Some(ExtrudeDirection::ProfileNormal { reversed }) => match reversed {
            None => feature.unstated.is_none().then_some(false),
            Some(Dimension::Literal(reversed)) => Some(*reversed),
            Some(Dimension::Parameter(_) | Dimension::Negated(_)) => None,
        },
        _ => None,
    }
}

/// One `export:edit.dropped` loss per design arena of `dropped`, naming each
/// edit by its path, with why where the write knows it.
fn dropped_losses(dropped: &[(String, Option<String>)]) -> Vec<LossNote> {
    let mut arenas: Vec<(EntityKind, Vec<String>)> = Vec::new();
    for (path, why) in dropped {
        let kind = ArenaName::ALL
            .iter()
            .zip(EntityKind::ALL.iter().copied())
            .find(|(arena, _)| {
                path.strip_prefix("design.")
                    .and_then(|path| path.strip_prefix(arena.as_str()))
                    .is_some_and(|rest| rest.starts_with('['))
            })
            .map_or(EntityKind::DesignScope, |(_, kind)| kind);
        let entry = match why {
            Some(why) => format!("{path} ({why})"),
            None => path.clone(),
        };
        match arenas.iter_mut().find(|(seen, _)| *seen == kind) {
            Some((_, paths)) => paths.push(entry),
            None => arenas.push((kind, vec![entry])),
        }
    }
    arenas
        .into_iter()
        .map(|(kind, paths)| {
            edit_dropped_note(
                kind,
                format!(
                    "the stored records of the SLDPRT source part do not carry these design \
                     edits, so the output keeps the stored state: {}",
                    paths.join("; ")
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
