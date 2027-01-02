//! Closed walks over links.
//!
//! A link is an edge of a face loop, given by its two end nodes.

pub(crate) fn closes<T: Copy + PartialEq>(links: &[[T; 2]]) -> bool {
    let Some(&[_, mut at]) = links.last() else {
        return false;
    };
    links
        .iter()
        .all(|&[start, end]| std::mem::replace(&mut at, end) == start)
}

/// Whether the edges, in any order, form one closed loop of at least three
/// edges with no edge that returns to its own node.
pub(crate) fn is_simple_cycle<T: Copy + PartialEq>(edges: &[[T; 2]]) -> bool {
    edges
        .first()
        .is_some_and(|&[start, _]| simple_cycle_walk(edges, start).is_some())
}

/// The walk from `start` around the one closed loop that the edges form, in
/// any stored order: each edge and whether it runs forward. The walk leaves
/// `start` along the first stored edge that holds it. `None` when the edges
/// are not one such loop of at least three edges with no edge that returns to
/// its own node.
pub(crate) fn simple_cycle_walk<T: Copy + PartialEq>(
    edges: &[[T; 2]],
    start: T,
) -> Option<Vec<(usize, bool)>> {
    if edges.len() < 3 || !meets_each_node_twice(edges) {
        return None;
    }
    let first = edges.iter().position(|edge| edge.contains(&start))?;
    let walk = walk_from(edges, first, start)?;
    (walk.len() == edges.len()).then_some(walk)
}

/// Every closed loop that the edges form, when each node joins two of them.
/// The loops are in the order of their first stored edge, which each walk
/// leaves forward.
pub(crate) fn cycle_walks<T: Copy + PartialEq>(
    edges: &[[T; 2]],
) -> Option<Vec<Vec<(usize, bool)>>> {
    if !meets_each_node_twice(edges) {
        return None;
    }
    let mut walked = vec![false; edges.len()];
    let mut walks = Vec::new();
    for (first, &[start, _]) in edges.iter().enumerate() {
        if walked.get(first) == Some(&true) {
            continue;
        }
        let walk = walk_from(edges, first, start)?;
        for &(index, _) in &walk {
            *walked.get_mut(index)? = true;
        }
        walks.push(walk);
    }
    Some(walks)
}

fn meets_each_node_twice<T: Copy + PartialEq>(edges: &[[T; 2]]) -> bool {
    let twice = |node: T| {
        edges
            .iter()
            .flatten()
            .filter(|&&other| other == node)
            .count()
            == 2
    };
    edges.iter().all(|&[a, b]| a != b && twice(a) && twice(b))
}

/// The loop that leaves `start` along the edge `first`, among edges that meet
/// each node twice.
fn walk_from<T: Copy + PartialEq>(
    edges: &[[T; 2]],
    first: usize,
    start: T,
) -> Option<Vec<(usize, bool)>> {
    let mut walk = Vec::new();
    let (mut index, mut at) = (first, start);
    while walk.len() < edges.len() {
        let &[a, b] = edges.get(index)?;
        walk.push((index, a == at));
        at = if a == at { b } else { a };
        if at == start {
            return Some(walk);
        }
        index = edges
            .iter()
            .enumerate()
            .position(|(other, edge)| other != index && edge.contains(&at))?;
    }
    None
}

/// The direction of each link along the closed walk. A link that returns to
/// its own node runs forward.
pub(crate) fn link_directions<T: Copy + PartialEq>(links: &[[T; 2]]) -> Option<Vec<bool>> {
    let walk = |first_forward: bool| {
        let (&[first, second], rest) = links.split_first()?;
        if first == second && !first_forward {
            return None;
        }
        let (start, mut at) = if first_forward {
            (first, second)
        } else {
            (second, first)
        };
        let mut directions = vec![first_forward];
        for &[first, second] in rest {
            let forward = match (first == at, second == at) {
                (true, _) => true,
                (false, true) => false,
                _ => return None,
            };
            directions.push(forward);
            at = if forward { second } else { first };
        }
        (at == start).then_some(directions)
    };
    match (walk(true), walk(false)) {
        (Some(directions), None) | (None, Some(directions)) => Some(directions),
        (Some(directions), Some(_)) if links.len() == 2 => Some(directions),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{closes, cycle_walks, is_simple_cycle, link_directions};

    #[test]
    fn a_simple_cycle_is_connected_and_meets_each_node_twice() {
        assert!(is_simple_cycle(&[[0, 1], [1, 2], [2, 0]]));
        assert!(is_simple_cycle(&[[2, 3], [1, 0], [3, 0], [2, 1]]));
        assert!(!is_simple_cycle(&[
            [0, 1],
            [1, 2],
            [2, 0],
            [3, 4],
            [4, 5],
            [5, 3],
        ]));
        assert!(!is_simple_cycle(&[[0, 1], [1, 0], [2, 3], [3, 2]]));
        assert!(!is_simple_cycle(&[[0, 1], [1, 0]]));
        assert!(!is_simple_cycle(&[[0, 0], [1, 2], [2, 1]]));
        assert!(!is_simple_cycle(&[[0, 1], [1, 2], [2, 3]]));
    }

    #[test]
    fn each_loop_of_degree_two_links_is_walked_once() {
        assert_eq!(cycle_walks(&[[0, 1], [2, 3], [2, 1], [3, 2], [2, 0]]), None);
        assert_eq!(
            cycle_walks(&[[0, 1], [3, 4], [2, 1], [4, 3], [2, 0]]),
            Some(vec![
                vec![(0, true), (2, false), (4, true)],
                vec![(1, true), (3, true)],
            ])
        );
    }

    #[test]
    fn a_walk_closes_when_each_link_starts_at_the_end_of_the_one_before() {
        assert!(closes(&[[0, 1], [1, 2], [2, 0]]));
        assert!(closes(&[[0, 0]]));
        assert!(!closes(&[[0, 1]]));
        assert!(!closes(&[[0, 1], [2, 1], [2, 0]]));
        assert!(!closes(&[[0, 1], [1, 2], [2, 3]]));
        assert!(!closes::<usize>(&[]));
    }

    #[test]
    fn the_shared_nodes_give_the_direction_of_each_link() {
        assert_eq!(
            link_directions(&[[0, 1], [2, 1], [2, 0]]),
            Some(vec![true, false, true])
        );
        assert_eq!(
            link_directions(&[[1, 0], [1, 2], [2, 0]]),
            Some(vec![false, true, true])
        );
    }

    #[test]
    fn two_links_between_the_same_nodes_run_the_first_one_forward() {
        assert_eq!(link_directions(&[[0, 1], [1, 0]]), Some(vec![true, true]));
        assert_eq!(link_directions(&[[0, 1], [0, 1]]), Some(vec![true, false]));
    }

    #[test]
    fn a_link_that_returns_to_its_own_node_runs_forward() {
        assert_eq!(link_directions(&[[0, 0]]), Some(vec![true]));
        assert_eq!(
            link_directions(&[[0, 1], [1, 1], [0, 1], [0, 0]]),
            Some(vec![true, true, false, true])
        );
    }

    #[test]
    fn links_without_one_closed_walk_have_no_directions() {
        assert_eq!(link_directions(&[[0, 1], [1, 2], [2, 3]]), None);
        assert_eq!(link_directions(&[[0, 1]]), None);
        assert_eq!(link_directions(&[[0, 1]; 4]), None);
        assert_eq!(link_directions::<usize>(&[]), None);
    }
}
