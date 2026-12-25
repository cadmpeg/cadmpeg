//! The points that the parameter objects of a stream write, and the features they belong to.

use super::{of_feature, MeasuredLength};

#[test]
fn a_feature_owns_the_parameters_numbered_between_the_feature_before_it_and_itself() {
    let length = |object, x| MeasuredLength {
        name: "D1".into(),
        object,
        start: [x, 0.0, 0.0],
        end: [x + 1.0, 0.0, 0.0],
    };
    let lengths = [length(40, 0.0), length(52, 1.0), length(60, 2.0)];
    assert_eq!(of_feature(&lengths, "D1", 50, 54), Some(&lengths[1]));
    assert_eq!(of_feature(&lengths, "D2", 50, 54), None);
    assert_eq!(of_feature(&lengths, "D1", 52, 54), None);
    // Two parameters of the name with other points name none; a repeated one is one.
    assert_eq!(of_feature(&lengths, "D1", 30, 54), None);
    let repeated = [length(52, 1.0), length(52, 1.0)];
    assert_eq!(of_feature(&repeated, "D1", 50, 54), Some(&repeated[0]));
}
