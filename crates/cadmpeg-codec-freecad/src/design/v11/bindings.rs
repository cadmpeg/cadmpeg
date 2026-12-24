// SPDX-License-Identifier: Apache-2.0
//! The `ExpressionEngine` entries whose target no design parameter holds, and
//! the hand of a helix whose `LeftHanded` property an expression binds.

use std::collections::HashMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{self, Expression, Neutral};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::report::loss::LossNote;

use crate::design::stored::StoredParameter;
use crate::loss::FreecadLossCode;
use crate::native::{ObjectRecord, PropertyRecord};

/// The property that selects the hand of a helix: left where it is true.
pub(super) const LEFT_HANDED: &str = "LeftHanded";

/// The parameter that states the hand which the `LeftHanded` parameter `flag`
/// selects.
pub(super) fn hand(flag: &ParameterId) -> Option<ParameterId> {
    ParameterId::mint(format!("{}:hand", flag.as_str())).ok()
}

/// Adds the hand parameter of each feature's Boolean `LeftHanded` parameter: a
/// text, `left` or `right`, whose expression reads the Boolean. A hand takes a
/// text (§5.14), so the parameter is not the source's own.
pub(super) fn append_hands(parameters: &mut Vec<DesignParameter>) {
    let hands = parameters
        .iter()
        .filter_map(|flag| {
            let Some(ParameterValue::Boolean(left)) = flag.value else {
                return None;
            };
            if !matches!(flag.owner, Some(ParameterOwner::Feature(_)))
                || flag.name.as_ref()?.as_str() != LEFT_HANDED
            {
                return None;
            }
            let reference = ParameterRef {
                target: RefTarget::Parameter(flag.id.clone()),
                through: None,
            };
            let tree = expr::parse("if($0, \"left\", \"right\")", &[reference], &[]).ok()?;
            Some(DesignParameter {
                id: hand(&flag.id)?,
                position: None,
                name: NonBlankString::new(format!("{LEFT_HANDED}.hand")),
                kind: Some(ValueKind::Text),
                definition: ParameterDefinition::Expression(Expression::Neutral(Neutral(tree))),
                value: Some(ParameterValue::Text(
                    if left { "left" } else { "right" }.to_owned(),
                )),
                ..flag.clone()
            })
        })
        .collect::<Vec<_>>();
    parameters.extend(hands);
    parameters.sort_by(|a, b| a.id.cmp(&b.id));
}

/// The loss of each object with a binding that no parameter of `parameters`
/// holds, by the object, naming each such path and its expression. A joint's
/// entries and a sketch's `AttachmentOffset` entries are charged where those
/// are projected, and a Body's enumeration entries as its configuration
/// tables. The bindings of a manufacturing object are not known here.
pub(super) fn unheld(
    parameters: [&[StoredParameter]; 2],
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
) -> Vec<(String, LossNote)> {
    let mut losses = Vec::new();
    let mut owned = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        owned
            .entry(property.owner.as_str())
            .or_default()
            .push(property);
    }
    let mut bound = HashMap::<&str, Vec<&StoredParameter>>::new();
    for parameter in parameters.into_iter().flatten() {
        if let Some(engine) = value(parameter, "expression_native_ref") {
            bound.entry(engine).or_default().push(parameter);
        }
    }
    for object in objects {
        let Some(held) = owned.get(object.id().as_str()) else {
            continue;
        };
        if held
            .iter()
            .any(|property| matches!(property.name.as_str(), "JointType" | "ObjectToGround"))
        {
            continue;
        }
        let Some(engine) = held
            .iter()
            .find(|property| property.name == "ExpressionEngine")
        else {
            continue;
        };
        let holders = bound.get(engine.id.as_str()).map_or(&[][..], Vec::as_slice);
        let unheld = engine
            .values()
            .iter()
            .filter(|entry| entry.tag == "Expression")
            .filter_map(|entry| {
                let path = entry.attributes.get("path")?;
                let expression = entry.attributes.get("expression")?;
                let elsewhere = (crate::design::is_sketch(&object.type_name)
                    && path.starts_with(".AttachmentOffset"))
                    || (crate::design::is_body(&object.type_name) && path.ends_with(".Enum"));
                (!elsewhere && !holders.iter().any(|parameter| holds(parameter, path)))
                    .then(|| format!("{path} = {expression}"))
            })
            .collect::<Vec<_>>();
        if !unheld.is_empty() {
            let note = FreecadLossCode::ParameterBindingUnheld.note(format!(
                "{}: no design parameter holds the expression bindings {}; they stay in the \
                 native ExpressionEngine record",
                object.id(),
                unheld.join(", ")
            ));
            losses.push((object.id().as_str().to_owned(), note));
        }
    }
    losses
}

/// Whether `parameter` is the target that `path` binds: the property or
/// component it is named by, or its sketch constraint by name or by index.
fn holds(parameter: &StoredParameter, path: &str) -> bool {
    let plain = path.strip_prefix('.').unwrap_or(path);
    parameter.name == plain
        || value(parameter, "source_name")
            .is_some_and(|name| plain.strip_prefix("Constraints.") == Some(name))
        || (value(parameter, "is_driving").is_some()
            && path == format!("Constraints[{}]", parameter.position))
}

fn value<'a>(parameter: &'a StoredParameter, key: &str) -> Option<&'a str> {
    parameter
        .properties
        .iter()
        .find(|(name, _)| name.as_str() == key)
        .map(|(_, value)| value.as_str())
}
