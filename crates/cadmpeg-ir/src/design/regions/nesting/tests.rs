// SPDX-License-Identifier: Apache-2.0
use super::Nesting;

fn circles(circles: &[(f64, f64)]) -> Nesting {
    Nesting::new(circles.len(), |outer, inner| {
        let ((at, radius), (held, small)) = (circles[outer], circles[inner]);
        (at - held).abs() + small < radius
    })
}

fn regions(nesting: &Nesting) -> Vec<(usize, Vec<usize>)> {
    nesting
        .alternating()
        .map(|(outer, holes)| (outer, holes.to_vec()))
        .collect()
}

#[test]
fn a_loop_is_a_hole_of_the_next_loop_around_it_and_an_island_two_deep() {
    let nesting = circles(&[(0.0, 1.0), (0.0, 9.0), (0.0, 4.0), (6.0, 1.0), (30.0, 2.0)]);
    assert_eq!(nesting.around(0), [1, 2]);
    assert_eq!(nesting.parent(0), Some(2));
    assert_eq!(nesting.inside(1), [2, 3]);
    assert_eq!(nesting.inside(2), [0]);
    assert_eq!(nesting.parent(4), None);
    assert!(nesting.contains(1, 0) && !nesting.contains(0, 1));
    assert!(nesting.related(0, 1) && !nesting.related(2, 3));
    assert_eq!(nesting.deepest(), 2);
    assert_eq!(
        regions(&nesting),
        [(0, vec![]), (1, vec![2, 3]), (4, vec![])]
    );
}

#[test]
fn a_loop_in_two_loops_that_cross_is_next_inside_both() {
    let nesting = circles(&[(0.0, 5.0), (4.0, 5.0), (2.0, 1.0)]);
    assert_eq!(nesting.inside(0), [2]);
    assert_eq!(nesting.inside(1), [2]);
    assert_eq!(nesting.parent(2), None);
}

#[test]
fn a_pair_without_an_answer_stops_the_search() {
    let mut asked = 0;
    let found = Nesting::try_new(3, |outer, inner| {
        asked += 1;
        if (outer, inner) == (2, 0) {
            return Err("unknown");
        }
        Ok(false)
    });
    assert_eq!(found, Err("unknown"));
    assert_eq!(asked, 2);
}

#[test]
fn no_loops_have_no_regions() {
    let nesting = Nesting::new(0, |_, _| true);
    assert_eq!(nesting.deepest(), 0);
    assert_eq!(nesting.outermost(), None);
    assert_eq!(regions(&nesting), []);
}

#[test]
fn the_outermost_loop_is_the_only_one_that_no_loop_holds() {
    let holes = [(-2.0, 1.0), (2.0, 1.0)];
    let within = |outer: (f64, f64)| circles(&[holes[0], outer, holes[1]]).outermost();
    assert_eq!(within((0.0, 5.0)), Some(1));
    assert_eq!(within((-2.0, 2.0)), None);
    assert_eq!(Nesting::new(2, |_, _| true).outermost(), None);
}

#[test]
fn the_largest_loop_is_outer_where_it_holds_the_rest_and_no_two_cross() {
    let outer = |inside: bool, cross: bool| {
        let Ok(outer) = super::outer_of_all(
            &[1.0, -9.0, 2.0],
            |_, outer| Ok::<_, std::convert::Infallible>(inside && outer == 1),
            |_, _| Ok(cross),
        );
        outer
    };
    assert_eq!(outer(true, false), Some(1));
    assert_eq!(outer(false, false), None);
    assert_eq!(outer(true, true), None);
}

#[test]
fn the_nearest_owner_is_the_smallest_outer_that_holds() {
    let mut outers = [9.0_f64, 1.0, 4.0];
    let Ok(owner) = Nesting::nearest_owner(
        &mut outers,
        |&area| area,
        |&area| Ok::<_, std::convert::Infallible>((area > 2.0).then_some(())),
    );
    assert_eq!(owner, Some((&4.0, ())));
}
