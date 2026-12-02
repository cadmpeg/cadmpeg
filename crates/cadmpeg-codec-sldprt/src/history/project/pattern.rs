// SPDX-License-Identifier: Apache-2.0
//! Native pattern classification.

use crate::classification::NativeClassKind;
use crate::records::Feature;

use crate::history::classify::feature_input_class;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativePatternClass {
    Linear,
    Circular,
    CurveDriven,
    Mirror,
}

pub(crate) fn pattern_form(feature: &Feature) -> Option<NativePatternClass> {
    let parse = |form: &str| {
        if ["linear", "linearpattern", "lpattern"]
            .iter()
            .any(|name| form.eq_ignore_ascii_case(name))
        {
            Some(NativePatternClass::Linear)
        } else if ["circular", "circularpattern", "cirpattern"]
            .iter()
            .any(|name| form.eq_ignore_ascii_case(name))
        {
            Some(NativePatternClass::Circular)
        } else if ["crvpattern", "curvepattern", "curvedrivenpattern"]
            .iter()
            .any(|name| form.eq_ignore_ascii_case(name))
        {
            Some(NativePatternClass::CurveDriven)
        } else if form.eq_ignore_ascii_case("mirror") {
            Some(NativePatternClass::Mirror)
        } else {
            None
        }
    };
    if feature_input_class(feature, NativeClassKind::LinearPattern) {
        return Some(NativePatternClass::Linear);
    }
    if feature_input_class(feature, NativeClassKind::CircularPattern) {
        return Some(NativePatternClass::Circular);
    }
    if feature_input_class(feature, NativeClassKind::CurvePattern) {
        return Some(NativePatternClass::CurveDriven);
    }
    if feature_input_class(feature, NativeClassKind::MirrorPattern) {
        return Some(NativePatternClass::Mirror);
    }
    if let Some(form) = parse(&feature.kind) {
        return Some(form);
    }
    if feature.xml_tag.eq_ignore_ascii_case("Mirror") {
        return Some(NativePatternClass::Mirror);
    }
    feature
        .xml_tag
        .eq_ignore_ascii_case("Pattern")
        .then(|| feature.properties.get("PatternType"))
        .flatten()
        .and_then(|form| parse(form))
}

pub(crate) fn parse_count(value: &str) -> Option<u32> {
    value.trim().parse().ok().filter(|count| *count > 0)
}
