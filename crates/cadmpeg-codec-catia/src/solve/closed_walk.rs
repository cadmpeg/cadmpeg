//! Closed walks over links in a fixed cyclic order.
//!
//! A link is an edge of a face loop, given by its two end nodes.

/// Whether each of `links`, directed from its first node to its second, starts
/// where the link before it ends. The last link precedes the first. No link
/// closes no walk.
pub(crate) fn closes<T: Copy + PartialEq>(links: &[[T; 2]]) -> bool {
    let Some(&[_, mut at]) = links.last() else {
        return false;
    };
    links
        .iter()
        .all(|&[start, end]| std::mem::replace(&mut at, end) == start)
}

/// Whether the closed walk over `links` runs each link from its first node to
/// its second.
///
/// Two links between the same two nodes close a walk in both directions. The
/// walk then runs the first link forward. `None` when no walk closes, or when
/// the nodes do not give the direction of a link.
pub(crate) fn link_directions<T: Copy + PartialEq>(links: &[[T; 2]]) -> Option<Vec<bool>> {
    let walk = |first_forward: bool| {
        let (&[first, second], rest) = links.split_first()?;
        let (start, mut at) = if first_forward {
            (first, second)
        } else {
            (second, first)
        };
        let mut directions = vec![first_forward];
        for &[first, second] in rest {
            let forward = match (first == at, second == at) {
                (true, false) => true,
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
    use super::{closes, link_directions};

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
    fn links_without_one_closed_walk_have_no_directions() {
        assert_eq!(link_directions(&[[0, 1], [1, 2], [2, 3]]), None);
        assert_eq!(link_directions(&[[0, 1]]), None);
        assert_eq!(link_directions(&[[0, 0]]), None);
        assert_eq!(link_directions(&[[0, 1], [1, 1], [1, 0]]), None);
        assert_eq!(link_directions(&[[0, 1]; 4]), None);
        assert_eq!(link_directions::<usize>(&[]), None);
    }
}
