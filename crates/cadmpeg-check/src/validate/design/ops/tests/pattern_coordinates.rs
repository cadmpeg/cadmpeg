// SPDX-License-Identifier: Apache-2.0
//! The instances and coordinates of a layout or stage.

use super::{
    assert_finding, assert_no_finding, feature, linear, linear_stage, named, pattern, skipped, with,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{
    ChainLayout, ChainLinks, CompositeStage, Locus, PatternLayout, ScaleLayout,
};
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::scalar::PositiveReal;

/// §6.5: a `Scale` layout's instance i and a `Composite` `Scale` stage's
/// slice are one coordinate each, so a composite with a `Scale` stage and no
/// `Native` stage has its index counted.
#[test]
fn a_scale_layout_or_stage_has_one_coordinate() {
    let scale = || ScaleLayout {
        factor: Some(Dimension::Literal(PositiveReal::new(2.0).unwrap())),
        count: Some(Dimension::Literal(2)),
        ..ScaleLayout::new(Locus::Centroid)
    };
    let composite =
        || PatternLayout::Composite(vec![linear_stage(2), CompositeStage::Scale(scale())]);
    let counted = "design.instance-index-other-one-coordinate-per";
    assert_finding(&with(pattern(composite(), vec![skipped(vec![1])])), counted);
    assert_finding(
        &with(pattern(composite(), vec![skipped(vec![1, 1, 1])])),
        counted,
    );
    assert_no_finding(
        &with(pattern(composite(), vec![skipped(vec![1, 0])])),
        counted,
    );
    assert_finding(
        &with(pattern(
            PatternLayout::Scale(scale()),
            vec![skipped(vec![1, 1])],
        )),
        counted,
    );
    assert_no_finding(
        &with(pattern(
            PatternLayout::Scale(scale()),
            vec![skipped(vec![1])],
        )),
        counted,
    );
}

/// Literal counts whose product no instance number holds state no number of
/// instances.
#[test]
fn a_composite_of_more_instances_than_a_number_holds_is_checked() {
    let stages = (0..3).map(|_| linear_stage(u32::MAX)).collect();
    assert_no_finding(
        &with(pattern(PatternLayout::Composite(stages), Vec::new())),
        "design.scale-stage-count-does-not-divide",
    );
}

#[test]
fn a_composite_scale_stage_divides_the_instances_before_it() {
    let scale = |count| {
        CompositeStage::Scale(ScaleLayout {
            factor: Some(Dimension::Literal(PositiveReal::new(2.0).unwrap())),
            count: Some(Dimension::Literal(count)),
            ..ScaleLayout::new(Locus::Centroid)
        })
    };
    let refused = "design.scale-stage-count-does-not-divide";
    assert_finding(
        &with(pattern(
            PatternLayout::Composite(vec![linear_stage(4), scale(3)]),
            Vec::new(),
        )),
        refused,
    );
    assert_no_finding(
        &with(pattern(
            PatternLayout::Composite(vec![linear_stage(4), scale(2)]),
            Vec::new(),
        )),
        refused,
    );
    assert_finding(
        &with(pattern(
            PatternLayout::Composite(vec![linear_stage(4), scale(1)]),
            Vec::new(),
        )),
        "design.bounded-value",
    );
}

/// §6.5: a `Follow` takes its indices from the followed pattern, so an index
/// outside that pattern's run names no instance.
#[test]
fn a_followed_pattern_states_the_range_of_its_followers_indices() {
    let following = |index| {
        let follow = PatternLayout::Follow(named(vec![Picked::new(PickTarget::Feature(feature(
            "fillet",
        )))]));
        let mut ir = with(pattern(follow, vec![skipped(vec![index])]));
        ir.design.features[1].definition.operation = pattern(linear(None, 3), Vec::new());
        ir
    };
    let outside = "design.instance-index-lies-outside-run-coordinate";
    assert_no_finding(&following(2), outside);
    assert_finding(&following(3), outside);
}

#[test]
fn a_chain_index_has_one_coordinate() {
    let chain = || {
        PatternLayout::Chain(ChainLayout {
            path: named(Vec::new()),
            links: ChainLinks::Connected(Vec::new()),
        })
    };
    let counted = "design.instance-index-other-one-coordinate-per";
    assert_finding(&with(pattern(chain(), vec![skipped(vec![1, 1])])), counted);
    assert_no_finding(&with(pattern(chain(), vec![skipped(vec![7])])), counted);
}
