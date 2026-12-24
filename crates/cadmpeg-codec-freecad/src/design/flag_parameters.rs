// SPDX-License-Identifier: Apache-2.0
//! The parameters of the Boolean properties that an expression binds.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};

use super::stored::{StoredParameter, StoredValue};
use super::{
    bool_property, design_identity_text, expression_binding, feature_id, is_design_object,
};
use crate::native::{ObjectRecord, PropertyRecord};

/// One parameter for each `App::PropertyBool` of a design object that its
/// `ExpressionEngine` binds, named as the property, owned by the object's
/// feature, and holding the expression and the stored value.
pub(super) fn append(
    ctx: &DecodeContext<'_>,
    reads: &mut Vec<StoredParameter>,
    objects: &[ObjectRecord],
    properties_by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
) -> Result<(), CodecError> {
    let mut existing = reads
        .iter()
        .filter_map(|parameter| Some((parameter.owner.clone()?, parameter.name.clone())))
        .collect::<HashSet<(FeatureId, String)>>();
    for object in objects
        .iter()
        .filter(|object| is_design_object(&object.type_name))
    {
        let owned = properties_by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        for property in owned
            .iter()
            .filter(|property| property.type_name == "App::PropertyBool")
        {
            let Some((engine, expression)) = expression_binding(owned, &property.name) else {
                continue;
            };
            let Some(value) = bool_property(ctx, owned, &property.name)? else {
                continue;
            };
            let owner = feature_id(object)?;
            if !existing.insert((owner.clone(), property.name.clone())) {
                continue;
            }
            reads.push(StoredParameter {
                id: ParameterId::mint(design_identity_text(
                    "parameter",
                    object,
                    format_args!(
                        ":{}",
                        cadmpeg_ir::ids::IdentityKey::encode_segment(&property.name)
                    ),
                ))
                .map_err(CodecError::malformed)?,
                owner: Some(owner),
                position: u32::try_from(property.order).map_err(|_| {
                    CodecError::malformed(format_args!(
                        "FreeCAD ordinal {} exceeds u32",
                        property.order
                    ))
                })?,
                name: property.name.clone(),
                expression,
                value: Some(StoredValue::Boolean(value)),
                properties: BTreeMap::from([(
                    cadmpeg_core::nonblank_literal!("expression_native_ref"),
                    engine,
                )]),
                native_ref: Some(property.id.clone()),
            });
        }
    }
    Ok(())
}
