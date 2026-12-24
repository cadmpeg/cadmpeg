// SPDX-License-Identifier: Apache-2.0

use super::{apart, ball, Place, Profile, Rail, Rails, Sample};

const RESOLUTION: f64 = 1.0e-5;
const EXACT: f64 = 1.0e-9;

/// The line of the places at the height zero, with its normal upward.
const LEVEL: Profile = Profile::Line {
    normal: [0.0, 1.0],
    offset: 0.0,
};
const AROUND: Profile = Profile::Circle {
    center: [0.0, 0.0],
    radius: 20.0,
};

#[test]
fn a_ball_inside_a_circle_and_a_line_through_its_centre_has_one_radius_at_both_contacts() {
    for radius in [0.5_f64, 1.0, 2.0, 4.0] {
        // The centre lies `radius` below the line and `20 - radius` from the
        // centre of the circle.
        let out = ((20.0 - radius).powi(2) - radius * radius).sqrt();
        let on_line = [out, 0.0];
        let stretch = 20.0 / (20.0 - radius);
        let on_circle = [out * stretch, -radius * stretch];
        let from_line = ball(on_line, (LEVEL, -1.0), (AROUND, -1.0), RESOLUTION).unwrap();
        let from_circle = ball(on_circle, (AROUND, -1.0), (LEVEL, -1.0), RESOLUTION).unwrap();
        assert!((from_line.radius - radius).abs() < EXACT);
        assert!((from_circle.radius - radius).abs() < EXACT);
        assert!(apart(from_line.contact, on_circle) < EXACT);
        assert!(apart(from_circle.contact, on_line) < EXACT);
        // The two forms that the comment of `ball` derives.
        assert!(((400.0 - out * out) / 40.0 - radius).abs() < EXACT);
        let depth = radius * stretch;
        assert!((20.0 * depth / (20.0 + depth) - radius).abs() < EXACT);
    }
}

#[test]
fn a_ball_outside_a_circle_touches_the_line_beyond_it() {
    let radius = 3.0_f64;
    // The ball stands on the line, outside the circle.
    let out = ((20.0 + radius).powi(2) - radius * radius).sqrt();
    let shown = ball([out, 0.0], (LEVEL, 1.0), (AROUND, 1.0), RESOLUTION).unwrap();
    assert!((shown.radius - radius).abs() < EXACT);
    let shrink = 20.0 / (20.0 + radius);
    assert!(apart(shown.contact, [out * shrink, radius * shrink]) < EXACT);
}

#[test]
fn a_ball_between_two_lines_is_its_contact_distance_times_the_factor_of_the_wedge() {
    // The lines open by 60 degrees around the ball.
    let angle = std::f64::consts::FRAC_PI_3;
    let slant = Profile::Line {
        normal: [-angle.sin(), angle.cos()],
        offset: 0.0,
    };
    let shown = ball([5.0, 0.0], (LEVEL, 1.0), (slant, -1.0), RESOLUTION).unwrap();
    assert!((shown.radius - 5.0 * (angle / 2.0).tan()).abs() < EXACT);
    let on_slant = [5.0 * angle.cos(), 5.0 * angle.sin()];
    assert!(apart(shown.contact, on_slant) < EXACT);
    // No ball above the level line touches the slanted one from above there.
    assert!(ball([5.0, 0.0], (LEVEL, 1.0), (slant, 1.0), RESOLUTION).is_none());
}

#[test]
fn a_ball_inside_a_circle_is_smaller_than_the_circle() {
    // Only a ball of the radius 30 touches the circle there and this line.
    let far = Profile::Line {
        normal: [0.0, 1.0],
        offset: 30.0,
    };
    let shown = ball([20.0, 0.0], (AROUND, -1.0), (far, 1.0), RESOLUTION);
    assert!(shown.is_none());
}

#[test]
fn two_profiles_meet_at_the_place_near_the_start_of_the_search() {
    for side in [1.0, -1.0] {
        let place = LEVEL.meeting(AROUND, [18.0 * side, -1.5]).unwrap();
        assert!(apart(place, [20.0 * side, 0.0]) < EXACT);
    }
    assert!(LEVEL.meeting(LEVEL, [1.0, 1.0]).is_none());
}

/// A rail on `profile` from the first to the second of `points`, over a length
/// of 10.
fn rail(profile: Profile, points: [Place; 2]) -> Rail {
    let samples = [0.0, 10.0].into_iter().zip(points);
    Rail {
        profile,
        samples: samples
            .map(|(station, point)| Sample { station, point })
            .collect(),
    }
}

#[test]
fn rails_on_both_sides_of_the_edge_give_a_distance_and_no_radius() {
    let upright = Profile::Line {
        normal: [1.0, 0.0],
        offset: 0.0,
    };
    let to_radius = |level: [Place; 2]| {
        let rails = vec![rail(LEVEL, level), rail(upright, [[0.0, 2.0], [0.0, 1.0]])];
        let rails = Rails::new(rails, [0.0, 0.0]).unwrap();
        let measured = rails.measure(RESOLUTION).unwrap();
        let distances = measured.places.iter().map(|(_, distance)| *distance);
        assert!(distances.eq([2.0, 1.0, 2.0, 1.0]));
        measured.to_radius
    };
    let factor = to_radius([[2.0, 0.0], [1.0, 0.0]]).unwrap();
    assert!((factor - 1.0).abs() < EXACT);
    // No ball touches the upright line on one side at the first point and at
    // the second.
    assert!(to_radius([[2.0, 0.0], [-1.0, 0.0]]).is_none());
}
