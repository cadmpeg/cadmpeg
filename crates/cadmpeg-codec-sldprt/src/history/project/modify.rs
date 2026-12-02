// SPDX-License-Identifier: Apache-2.0
//! Native feature classifications used by the design reader.

use crate::history::classify::is_fillet;
use crate::history::literals::dimension_display;
use crate::records::{BodyRetention, Feature};

pub(crate) fn fillet_radius_parameter_has_native_display(
    feature: &Feature,
    name: &str,
    expression: &str,
) -> bool {
    is_fillet(feature)
        && if variable_fillet(feature) {
            crate::resolved_features::selections::variable_fillet_dimension_index_for_feature(
                feature, name,
            )
            .is_some()
        } else {
            name == "D1"
        }
        && dimension_display(expression).is_some()
}

pub(crate) fn variable_fillet(feature: &Feature) -> bool {
    feature.kind.eq_ignore_ascii_case("VarFillet")
        || feature
            .input_class
            .as_deref()
            .is_some_and(|class| class.eq_ignore_ascii_case("VarFillet_c"))
}

pub(crate) fn body_retention_mode(feature: &Feature) -> Option<BodyRetention> {
    let value = feature
        .properties
        .get("Mode")
        .map_or(feature.kind.as_str(), String::as_str);
    if ["delete", "deletebody", "body-delete"]
        .iter()
        .any(|name| value.eq_ignore_ascii_case(name))
    {
        Some(BodyRetention::DeleteSelected)
    } else if ["keep", "keepbody"]
        .iter()
        .any(|name| value.eq_ignore_ascii_case(name))
    {
        Some(BodyRetention::KeepSelected)
    } else if feature.xml_tag.eq_ignore_ascii_case("DeleteBody") {
        Some(BodyRetention::DeleteSelected)
    } else if feature.xml_tag.eq_ignore_ascii_case("KeepBody") {
        Some(BodyRetention::KeepSelected)
    } else if feature.kind.trim().eq_ignore_ascii_case("Body-Delete/Keep") {
        Some(BodyRetention::Unresolved)
    } else {
        None
    }
}
