// SPDX-License-Identifier: Apache-2.0
//! A Body, the copy of a base feature, and an imported shape as their
//! properties store them.
//!
//! `arena` is the feature-arena copy. The design statement matches the record.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::operation_settings::GeometryImportFormat;
use cadmpeg_ir::features::tree::{FeatureTreeNodeRole, TreeChildren};
use cadmpeg_ir::features::{FeatureId, FeatureOperation};

use super::PropertyRecord;
use crate::native::LinkTarget;
use crate::product::ParentMap;

/// A `PartDesign::Body`: the features it holds, in the order its membership
/// list names them, and its `Tip` where the Body holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadBody {
    pub(super) children: Vec<FeatureId>,
    pub(super) tip: Option<FeatureId>,
}

impl ReadBody {
    /// The feature-arena copy. `None` where a feature is listed twice.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::TreeNode {
            role: FeatureTreeNodeRole::SolidBodies,
            children: TreeChildren::new(self.children.clone(), self.tip.clone()).ok()?,
        })
    }
}

pub(super) fn read(
    body: &str,
    properties: &[&PropertyRecord],
    feature_ids: &HashMap<&str, FeatureId>,
    parent_map: &ParentMap<'_>,
) -> Option<ReadBody> {
    if !super::body_membership_carrier_is_valid(properties) {
        return None;
    }
    let children = super::body_membership_property(properties)
        .map(PropertyRecord::links)
        .unwrap_or_default()
        .iter()
        .filter_map(|link| link.as_ref()?.object())
        .filter(|target| parent_map.coordinate(target) == Some(body))
        .filter_map(|target| feature_ids.get(target).cloned())
        .collect::<Vec<_>>();
    let tip = match read_tip(properties, feature_ids) {
        Tip::Valid(tip) => tip.filter(|tip| children.contains(tip)),
        Tip::Invalid => return None,
    };
    Some(ReadBody { children, tip })
}

enum Tip {
    Valid(Option<FeatureId>),
    Invalid,
}

fn read_tip(properties: &[&PropertyRecord], feature_ids: &HashMap<&str, FeatureId>) -> Tip {
    let Some(property) = super::property(properties, "Tip") else {
        return Tip::Valid(None);
    };
    if property.type_name != "App::PropertyLink" {
        return Tip::Invalid;
    }
    match property.links() {
        [] | [None] => Tip::Valid(None),
        [Some(link)]
            if link.subelements().is_empty()
                && link.document().is_none()
                && link.document_attribute().is_none() =>
        {
            let Some(target) = link.object() else {
                return Tip::Valid(None);
            };
            match feature_ids.get(target) {
                Some(feature) => Tip::Valid(Some(feature.clone())),
                None => Tip::Invalid,
            }
        }
        _ => Tip::Invalid,
    }
}

/// The feature a `PartDesign::FeatureBase` copies.
pub(super) fn read_base(
    properties: &[&PropertyRecord],
    feature_ids: &HashMap<&str, FeatureId>,
) -> Option<FeatureId> {
    let mut base_properties = properties
        .iter()
        .filter(|property| property.name == "BaseFeature");
    let property = base_properties.next()?;
    if base_properties.next().is_some() || property.type_name != "App::PropertyLink" {
        return None;
    }
    let [link] = property.links() else {
        return None;
    };
    let source = link.as_ref().and_then(LinkTarget::object)?;
    feature_ids.get(source).cloned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadImportFormat {
    Step,
    Iges,
    Brep,
}

/// An imported shape and the file it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadImport {
    pub(super) path: String,
    pub(super) format: ReadImportFormat,
}

impl ReadImport {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::ImportedGeometry {
            path: self.path.clone().try_into().ok()?,
            format: match self.format {
                ReadImportFormat::Step => GeometryImportFormat::Step,
                ReadImportFormat::Iges => GeometryImportFormat::Iges,
                ReadImportFormat::Brep => GeometryImportFormat::Brep,
            },
        })
    }
}

pub(super) fn read_import(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadImport>, CodecError> {
    let property = required!(super::property(properties, "FileName"));
    let path = required!(super::string_property_value(ctx, property)?);
    let format = match kind {
        "Part::ImportStep" => ReadImportFormat::Step,
        "Part::ImportIges" => ReadImportFormat::Iges,
        "Part::ImportBrep" | "Part::CurveNet" => ReadImportFormat::Brep,
        _ => return Ok(None),
    };
    Ok((!path.is_empty()).then_some(ReadImport { path, format }))
}
