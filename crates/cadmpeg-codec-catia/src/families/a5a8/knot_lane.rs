use crate::nurbs::pole_count;
use cadmpeg_ir::scalar::FiniteReal;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct A8KnotLane {
    distinct: Vec<FiniteReal>,
    multiplicities: Vec<u32>,
}

impl A8KnotLane {
    #[cfg(test)]
    pub(super) fn multiplicities(&self) -> &[u32] {
        &self.multiplicities
    }

    pub(super) fn try_new(distinct: Vec<FiniteReal>, multiplicities: Vec<u32>) -> Option<Self> {
        (!distinct.is_empty()
            && distinct.len() == multiplicities.len()
            && multiplicities.iter().all(|&value| value > 0)
            && distinct
                .windows(2)
                .all(|pair| pair[0].get() < pair[1].get()))
        .then_some(Self {
            distinct,
            multiplicities,
        })
    }

    pub(super) fn expanded(&self, degree: u32) -> Option<Vec<f64>> {
        if self.pole_count(degree)? <= degree {
            return None;
        }
        let mut expanded = Vec::new();
        for (knot, &multiplicity) in self.distinct.iter().zip(&self.multiplicities) {
            let repeats = cadmpeg_core::decode::index_from_u32(multiplicity);
            expanded.extend(std::iter::repeat_with(|| knot.get()).take(repeats));
        }
        Some(expanded)
    }

    pub(super) fn pole_count(&self, degree: u32) -> Option<u32> {
        pole_count(&self.multiplicities, degree)
    }
}
