// SPDX-License-Identifier: Apache-2.0
//! Editable `PartDesign` history from the neutral design layer.
//!
//! The writer emits each solid body as a `PartDesign::Body` with its origin,
//! each used planar sketch as a `Sketcher::SketchObject`, and each feature it
//! can lower as the `PartDesign` feature that `FreeCAD` rebuilds on
//! recompute. Parameters become aliased cells of the `Parameters`
//! spreadsheet, and the properties and constraints they drive bind to those
//! cells. The writer embeds no kernel: it states construction inputs and
//! leaves the B-rep to the target engine.

mod features;
mod parameters;
mod sketches;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionKind, InputReference, Relation, Subject,
};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};
use crate::loss::FreecadLossCode;
use crate::property_type::{LinkForm, BOOL_TAG, FLOAT_TAG, INTEGER_TAG, STRING_TAG, VECTOR_TAG};
use parameters::{Bound, Sheet};

/// What the design writer wrote.
pub(super) struct Written {
    /// The `PartDesign::Body` object names, in creation order.
    pub(super) bodies: Vec<String>,
    /// The last solid feature of each body, whose shape the body shows.
    pub(super) tips: Vec<String>,
    /// The spreadsheet object name, when the sheet has cells.
    pub(super) sheet: Option<String>,
    /// Ids of the design records that the history holds.
    pub(super) held: BTreeSet<String>,
}

/// A `PartDesign::Body` under construction.
struct Body {
    name: String,
    /// Origin feature object names by role.
    origin: BTreeMap<&'static str, String>,
    group: Vec<String>,
    /// The last solid feature, which is the next feature's base and the tip.
    tip: Option<String>,
}

/// The one pick that a construction takes unchanged. An offset, an angle, a
/// reversal, a second input or a later step makes another element of it.
fn unmodified_pick<K: ConstructionKind>(construction: &Construction<K>) -> Option<&PickTarget> {
    let [input] = construction.inputs.as_slice() else {
        return None;
    };
    let coincident = input
        .role
        .as_ref()
        .is_none_or(|role| role.subject == Subject::Whole && role.relation == Relation::Coincident);
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return None;
    };
    let Picks::Named(members) = &selection.picks else {
        return None;
    };
    let [picked] = members.as_slice() else {
        return None;
    };
    (coincident
        && construction.after.is_empty()
        && input.value.is_none()
        && input.reversed != Some(true)
        && picked.context.is_none())
    .then_some(&picked.target)
}

/// The principal entity that a construction takes unchanged.
fn principal_pick<K: ConstructionKind>(construction: &Construction<K>) -> Option<PrincipalEntity> {
    match unmodified_pick(construction)? {
        PickTarget::Principal {
            entity,
            container: None,
        } => Some(*entity),
        _ => None,
    }
}

/// The datum plane that a construction takes unchanged.
fn picked_plane<'a, K: ConstructionKind>(
    ir: &'a CadIr,
    construction: &Construction<K>,
) -> Option<&'a Construction<kinds::Plane>> {
    let PickTarget::Datum {
        feature,
        part: None,
    } = unmodified_pick(construction)?
    else {
        return None;
    };
    let datum = ir
        .design
        .features
        .iter()
        .find(|candidate| candidate.id == *feature)?;
    match &datum.definition.operation {
        FeatureOperation::Datum(datum) => match &datum.element {
            DatumElement::Plane(plane) => Some(plane),
            _ => None,
        },
        _ => None,
    }
}

/// The output document state shared by the design writer's parts.
pub(super) struct Out<'a> {
    ir: &'a CadIr,
    builder: &'a mut FcstdDocumentBuilder,
    losses: &'a mut Vec<LossNote>,
    sheet: Sheet,
    expressions: BTreeMap<String, Vec<(String, String)>>,
    /// Names that an object holds or that the caller gives to a later one.
    names: BTreeSet<String>,
    bodies: Vec<Body>,
    held: BTreeSet<String>,
}

fn attributes(pairs: &[(&str, String)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect()
}

pub(super) fn element(
    tag: &str,
    pairs: &[(&str, String)],
    children: Vec<FcstdPropertyValue>,
) -> FcstdPropertyValue {
    FcstdPropertyValue::element(tag, attributes(pairs), children)
}

/// An object name from a source label: an identifier of ASCII letters,
/// digits and underscores that starts with a letter.
fn object_name(label: &str) -> String {
    let mut name = String::new();
    for character in label.chars() {
        if character.is_ascii_alphanumeric() {
            name.push(character);
        } else if !name.ends_with('_') {
            name.push('_');
        }
    }
    let name = name.trim_matches('_');
    if name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        name.to_owned()
    } else {
        format!("Feature_{name}")
    }
}

/// The `PropertyPlacement` attributes of a rigid frame: origin and the
/// images of the local x and y axes.
pub(super) fn frame_placement(
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
) -> Result<FcstdPropertyValue, CodecError> {
    let z = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    let transform = Transform::affine([
        [x[0], y[0], z[0], origin[0]],
        [x[1], y[1], z[1], origin[1]],
        [x[2], y[2], z[2], origin[2]],
    ])
    .ok_or_else(|| CodecError::malformed("design frame is not finite"))?;
    super::synthesis::placement_value(transform)
}

impl Out<'_> {
    /// Add an object with a free name derived from `base`.
    fn object(&mut self, base: &str, type_name: &str, label: &str) -> Result<String, CodecError> {
        let base = object_name(base);
        let mut name = base.clone();
        let mut counter = 1;
        while self.names.contains(&name) || self.builder.has_object(&name) {
            name = format!("{base}{counter:03}");
            counter += 1;
        }
        self.names.insert(name.clone());
        self.builder.add_object(&name, type_name)?;
        self.string(&name, "Label", label)?;
        Ok(name)
    }

    fn property(
        &mut self,
        object: &str,
        name: &str,
        type_name: &str,
        value: FcstdPropertyValue,
    ) -> Result<(), CodecError> {
        self.builder
            .add_property(object, name, type_name, vec![value])?;
        Ok(())
    }

    fn string(&mut self, object: &str, name: &str, text: &str) -> Result<(), CodecError> {
        self.property(
            object,
            name,
            "App::PropertyString",
            element(STRING_TAG, &[("value", text.to_owned())], vec![]),
        )
    }

    fn boolean(&mut self, object: &str, name: &str, value: bool) -> Result<(), CodecError> {
        self.property(
            object,
            name,
            "App::PropertyBool",
            element(BOOL_TAG, &[("value", value.to_string())], vec![]),
        )
    }

    fn float(
        &mut self,
        object: &str,
        name: &str,
        type_name: &str,
        value: f64,
    ) -> Result<(), CodecError> {
        self.property(
            object,
            name,
            type_name,
            element(FLOAT_TAG, &[("value", value.to_string())], vec![]),
        )
    }

    fn integer(
        &mut self,
        object: &str,
        name: &str,
        type_name: &str,
        value: i64,
    ) -> Result<(), CodecError> {
        self.property(
            object,
            name,
            type_name,
            element(INTEGER_TAG, &[("value", value.to_string())], vec![]),
        )
    }

    /// An enumeration value by its index in the property's fixed list.
    fn enumeration(&mut self, object: &str, name: &str, index: i64) -> Result<(), CodecError> {
        self.integer(object, name, "App::PropertyEnumeration", index)
    }

    fn vector(&mut self, object: &str, name: &str, value: [f64; 3]) -> Result<(), CodecError> {
        let [x, y, z] = value.map(|component| component.to_string());
        self.property(
            object,
            name,
            "App::PropertyVector",
            element(
                VECTOR_TAG,
                &[("valueX", x), ("valueY", y), ("valueZ", z)],
                vec![],
            ),
        )
    }

    fn link(&mut self, object: &str, name: &str, target: &str) -> Result<(), CodecError> {
        self.property(
            object,
            name,
            "App::PropertyLink",
            element(
                LinkForm::Link.root(),
                &[("value", target.to_owned())],
                vec![],
            ),
        )
    }

    fn link_sub(
        &mut self,
        object: &str,
        name: &str,
        target: &str,
        subs: &[String],
    ) -> Result<(), CodecError> {
        self.property(
            object,
            name,
            "App::PropertyLinkSub",
            element(
                LinkForm::LinkSub.root(),
                &[
                    ("value", target.to_owned()),
                    ("count", subs.len().to_string()),
                ],
                subs.iter()
                    .map(|sub| {
                        element(
                            crate::property_type::SUB_TAG,
                            &[("value", sub.clone())],
                            vec![],
                        )
                    })
                    .collect(),
            ),
        )
    }

    fn link_list(
        &mut self,
        object: &str,
        name: &str,
        targets: &[String],
    ) -> Result<(), CodecError> {
        self.property(
            object,
            name,
            "App::PropertyLinkList",
            element(
                LinkForm::LinkList.root(),
                &[("count", targets.len().to_string())],
                targets
                    .iter()
                    .map(|target| {
                        element(LinkForm::Link.root(), &[("value", target.clone())], vec![])
                    })
                    .collect(),
            ),
        )
    }

    /// Attach `object` to the body origin's XY plane with `offset`, so that
    /// `FreeCAD` places it on recompute.
    fn attach(
        &mut self,
        object: &str,
        body: usize,
        map_mode: i64,
        offset: FcstdPropertyValue,
    ) -> Result<(), CodecError> {
        let plane = self.bodies[body].origin["XY_Plane"].clone();
        self.property(
            object,
            "AttachmentSupport",
            "App::PropertyLinkSubList",
            element(
                LinkForm::LinkSubList.root(),
                &[("count", "1".into())],
                vec![element(
                    LinkForm::Link.root(),
                    &[("obj", plane), ("sub", String::new())],
                    vec![],
                )],
            ),
        )?;
        self.enumeration(object, "MapMode", map_mode)?;
        self.property(object, "AttachmentOffset", "App::PropertyPlacement", offset)
    }

    fn expression(&mut self, object: &str, path: &str, expression: String) {
        self.expressions
            .entry(object.to_owned())
            .or_default()
            .push((path.to_owned(), expression));
    }

    /// A float property set from a bound value, with its cell binding.
    fn bound(
        &mut self,
        object: &str,
        name: &str,
        type_name: &str,
        bound: &Bound,
    ) -> Result<(), CodecError> {
        self.float(object, name, type_name, bound.value)?;
        if let Some(expression) = &bound.expression {
            self.expression(object, name, expression.clone());
        }
        Ok(())
    }

    fn loss(&mut self, code: FreecadLossCode, message: String) {
        self.losses.push(code.note(message));
    }

    fn new_body(&mut self, label: &str) -> Result<usize, CodecError> {
        let name = self.object("Body", "PartDesign::Body", label)?;
        let origin_name = self.object("Origin", "App::Origin", "Origin")?;
        let mut origin = BTreeMap::new();
        let mut features = Vec::new();
        for (type_name, role, rotation) in super::synthesis::ORIGIN {
            let feature = self.object(role, type_name, role)?;
            self.string(&feature, "Role", role)?;
            self.property(
                &feature,
                "Placement",
                "App::PropertyPlacement",
                super::synthesis::quaternion_placement(rotation),
            )?;
            origin.insert(role, feature.clone());
            features.push(feature);
        }
        self.link_list(&origin_name, "OriginFeatures", &features)?;
        self.link(&name, "Origin", &origin_name)?;
        self.bodies.push(Body {
            name,
            origin,
            group: Vec::new(),
            tip: None,
        });
        Ok(self.bodies.len() - 1)
    }

    fn finish(mut self) -> Result<Written, CodecError> {
        let bodies = self
            .bodies
            .iter()
            .map(|body| (body.name.clone(), body.group.clone(), body.tip.clone()))
            .collect::<Vec<_>>();
        for (name, group, tip) in &bodies {
            self.link_list(name, "Group", group)?;
            if let Some(tip) = tip {
                self.link(name, "Tip", tip)?;
            }
        }
        let sheet = if self.sheet.is_empty() {
            None
        } else {
            let name = self.object(parameters::SHEET, "Spreadsheet::Sheet", parameters::SHEET)?;
            let cells = self.sheet.cells();
            self.property(&name, "cells", "Spreadsheet::PropertySheet", cells)?;
            self.held
                .extend(self.sheet.written().map(|id| id.as_str().to_owned()));
            Some(name)
        };
        for (object, entries) in std::mem::take(&mut self.expressions) {
            let values = entries
                .into_iter()
                .map(|(path, expression)| {
                    element(
                        crate::property_type::EXPRESSION_TAG,
                        &[("path", path), ("expression", expression)],
                        vec![],
                    )
                })
                .collect::<Vec<_>>();
            self.property(
                &object,
                "ExpressionEngine",
                "App::PropertyExpressionEngine",
                element(
                    crate::property_type::EXPRESSION_ENGINE_TAG,
                    &[("count", values.len().to_string())],
                    values,
                ),
            )?;
        }
        Ok(Written {
            tips: (bodies.iter())
                .filter_map(|(_, _, tip)| tip.clone())
                .collect(),
            bodies: bodies.into_iter().map(|(name, _, _)| name).collect(),
            sheet,
            held: self.held,
        })
    }
}

/// The features of the design in history order: the members of the first
/// timeline container, else the feature arena order.
fn timeline(ir: &CadIr) -> Vec<&FeatureId> {
    for container in &ir.design.containers {
        if let Container::Ordered {
            kind: OrderedKind::Timeline,
            members,
            ..
        } = container
        {
            return members
                .iter()
                .filter_map(|member| match member {
                    Member::Feature(id) => Some(id),
                    Member::Container(_) => None,
                })
                .collect();
        }
    }
    ir.design
        .features
        .iter()
        .map(|feature| &feature.id)
        .collect()
}

/// Whether `ir` has a design history that the writer lowers.
pub(super) fn applies(ir: &CadIr) -> bool {
    ir.design
        .features
        .iter()
        .any(|feature| features::is_solid(&feature.definition.operation))
}

/// Whether the writer lowers an operation of `ir` that the parametric plan has
/// no form for.
pub(super) fn exceeds_parametric(ir: &CadIr) -> bool {
    applies(ir)
        && (ir.design.features.iter())
            .any(|feature| features::exceeds_parametric(&feature.definition.operation))
}

/// Write the design history of `ir`, when it has solid features. No object
/// takes a name in `reserved`.
pub(super) fn write(
    ir: &CadIr,
    builder: &mut FcstdDocumentBuilder,
    losses: &mut Vec<LossNote>,
    reserved: BTreeSet<String>,
) -> Result<Option<Written>, CodecError> {
    if !applies(ir) {
        return Ok(None);
    }
    let mut out = Out {
        ir,
        builder,
        losses,
        sheet: Sheet::default(),
        expressions: BTreeMap::new(),
        names: reserved,
        bodies: Vec::new(),
        held: BTreeSet::new(),
    };
    let mut history = features::History::default();
    for id in timeline(ir) {
        let Some(feature) = ir.design.features.iter().find(|feature| feature.id == *id) else {
            continue;
        };
        history.feature(&mut out, feature)?;
    }
    history.finish(&mut out)?;
    out.finish().map(Some)
}

#[cfg(test)]
mod tests;
