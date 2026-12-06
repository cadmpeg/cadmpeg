// SPDX-License-Identifier: Apache-2.0

use super::{AnnotationBuilder, IdScope, ParameterId, StreamHandle};

/// Notes where the file stores each expression that a design parameter states.
pub(in crate::native) fn note_expression_parameters(
    expressions: &[crate::native::om::ParameterFormula],
    annotations: &mut AnnotationBuilder,
) {
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    for expression in expressions {
        if let Some(id) = expression_parameter_id(&expression.id) {
            annotations.note(&id, &stream, expression.source_offset, Some("Number"));
        }
    }
}

pub(crate) fn expression_parameter_id(expression_id: &str) -> Option<ParameterId> {
    let (section, key) = expression_id.split_once(":expression#")?;
    IdScope::of(section)?.try_id(&cadmpeg_ir::identity_component!("parameter"), key)
}
