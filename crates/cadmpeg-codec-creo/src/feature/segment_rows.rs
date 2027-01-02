// SPDX-License-Identifier: Apache-2.0
//! Segment identity admission and source row order.

use super::definitions::{
    FeatureBoundedCurveSegment, FeatureCenteredLineSegment, FeatureCircleSegment,
    FeatureConicSegment, FeatureOpaqueSegment, FeaturePointSegment, FeatureReferenceLineSegment,
    FeatureSegment,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SegmentRow {
    Ordinary(FeatureSegment),
    Circle(FeatureCircleSegment),
    Point(FeaturePointSegment),
    CenteredLine(FeatureCenteredLineSegment),
    ReferenceLine(FeatureReferenceLineSegment),
    BoundedCurve(FeatureBoundedCurveSegment),
    Conic(FeatureConicSegment),
    Opaque(FeatureOpaqueSegment),
}

impl SegmentRow {
    fn header(&self) -> (u32, usize) {
        match self {
            Self::Ordinary(row) => (row.external_id, row.offset),
            Self::Circle(row) => (row.external_id, row.offset),
            Self::Point(row) => (row.external_id, row.offset),
            Self::CenteredLine(row) => (row.external_id, row.offset),
            Self::ReferenceLine(row) => (row.external_id, row.offset),
            Self::BoundedCurve(row) => (row.external_id, row.offset),
            Self::Conic(row) => (row.external_id, row.offset),
            Self::Opaque(row) => (row.external_id, row.offset),
        }
    }

    pub(crate) fn construction(&self) -> bool {
        match self {
            Self::Ordinary(row) => row.construction,
            Self::Circle(row) => row.construction,
            Self::Point(row) => row.construction,
            Self::CenteredLine(row) => row.construction,
            Self::ReferenceLine(row) => row.construction,
            Self::BoundedCurve(row) => row.construction,
            Self::Conic(row) => row.construction,
            Self::Opaque(row) => row.construction,
        }
    }

    fn external_id(&self) -> u32 {
        self.header().0
    }

    fn add_offset(&mut self, base: usize) {
        let offset = match self {
            Self::Ordinary(row) => &mut row.offset,
            Self::Circle(row) => &mut row.offset,
            Self::Point(row) => &mut row.offset,
            Self::CenteredLine(row) => &mut row.offset,
            Self::ReferenceLine(row) => &mut row.offset,
            Self::BoundedCurve(row) => &mut row.offset,
            Self::Conic(row) => &mut row.offset,
            Self::Opaque(row) => &mut row.offset,
        };
        add_offset(offset, base);
    }

    fn offset(&self) -> usize {
        self.header().1
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SegmentRows {
    rows: Vec<SegmentRow>,
    identities: BTreeMap<u32, Option<usize>>,
    rows_end: usize,
    skipped_bytes: bool,
}

#[cfg(test)]
impl FromIterator<SegmentRow> for SegmentRows {
    fn from_iter<T: IntoIterator<Item = SegmentRow>>(rows: T) -> Self {
        Self::from_parsed_rows(rows.into_iter().collect(), 0)
    }
}

impl SegmentRows {
    pub(crate) fn from_parsed_rows(rows: Vec<SegmentRow>, rows_end: usize) -> Self {
        let mut identities = BTreeMap::new();
        for (ordinal, row) in rows.iter().enumerate() {
            cadmpeg_core::decode::insert_unique(&mut identities, row.external_id(), ordinal);
        }
        Self {
            rows,
            identities,
            rows_end,
            skipped_bytes: false,
        }
    }

    pub(crate) fn with_skipped_bytes(mut self, skipped_bytes: bool) -> Self {
        self.skipped_bytes = skipped_bytes;
        self
    }

    pub(crate) fn has_skipped_bytes(&self) -> bool {
        self.skipped_bytes
    }

    pub(crate) fn rows_end(&self) -> usize {
        self.rows_end
    }

    pub(crate) fn offsets(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().map(SegmentRow::offset)
    }

    #[cfg(test)]
    pub(crate) fn insert(&mut self, row: SegmentRow) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.push(row);
        *self = Self::from_parsed_rows(rows, self.rows_end);
    }

    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn get(&self, id: u32) -> Option<&SegmentRow> {
        self.rows.get((*self.identities.get(&id)?)?)
    }

    /// The row at a zero-based position of the table.
    pub(crate) fn at(&self, ordinal: usize) -> Option<&SegmentRow> {
        self.rows.get(ordinal)
    }

    pub(crate) fn excludes_profile(&self, id: u32) -> bool {
        match self.get(id) {
            Some(SegmentRow::ReferenceLine(_) | SegmentRow::CenteredLine(_)) => true,
            Some(row) => row.construction(),
            None => self.contains_id(id),
        }
    }

    pub(crate) fn contains_id(&self, id: u32) -> bool {
        self.identities.contains_key(&id)
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.identities.keys().copied()
    }

    pub(crate) fn unique_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.identities
            .iter()
            .filter_map(|(&id, ordinal)| ordinal.map(|_| id))
    }

    pub(crate) fn conflicting_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.identities
            .iter()
            .filter_map(|(&id, ordinal)| ordinal.is_none().then_some(id))
    }

    fn select<'a, T: 'a>(
        &'a self,
        select: impl Fn(&'a SegmentRow) -> Option<&'a T>,
    ) -> impl Iterator<Item = &'a T> {
        self.rows.iter().filter_map(select)
    }

    #[cfg(test)]
    fn iter(&self) -> impl Iterator<Item = &SegmentRow> {
        self.select(Some)
    }

    pub(crate) fn add_offset(&mut self, base: usize) {
        for row in &mut self.rows {
            row.add_offset(base);
        }
        add_offset(&mut self.rows_end, base);
    }

    pub(crate) fn ordinary(&self) -> impl Iterator<Item = &FeatureSegment> {
        self.select(|row| match row {
            SegmentRow::Ordinary(row) => Some(row),
            _ => None,
        })
    }

    pub(crate) fn circles(&self) -> impl Iterator<Item = &FeatureCircleSegment> {
        self.select(|row| match row {
            SegmentRow::Circle(row) => Some(row),
            _ => None,
        })
    }

    pub(crate) fn points(&self) -> impl Iterator<Item = &FeaturePointSegment> {
        self.select(|row| match row {
            SegmentRow::Point(row) => Some(row),
            _ => None,
        })
    }

    pub(crate) fn centered_lines(&self) -> impl Iterator<Item = &FeatureCenteredLineSegment> {
        self.select(|row| match row {
            SegmentRow::CenteredLine(row) => Some(row),
            _ => None,
        })
    }

    pub(crate) fn reference_lines(&self) -> impl Iterator<Item = &FeatureReferenceLineSegment> {
        self.select(|row| match row {
            SegmentRow::ReferenceLine(row) => Some(row),
            _ => None,
        })
    }

    pub(crate) fn bounded_curves(&self) -> impl Iterator<Item = &FeatureBoundedCurveSegment> {
        self.select(|row| match row {
            SegmentRow::BoundedCurve(row) => Some(row),
            _ => None,
        })
    }

    pub(crate) fn conics(&self) -> impl Iterator<Item = &FeatureConicSegment> {
        self.select(|row| match row {
            SegmentRow::Conic(row) => Some(row),
            _ => None,
        })
    }

    pub(crate) fn opaque(&self) -> impl Iterator<Item = &FeatureOpaqueSegment> {
        self.select(|row| match row {
            SegmentRow::Opaque(row) => Some(row),
            _ => None,
        })
    }
}

fn add_offset(offset: &mut usize, base: usize) {
    let shifted = offset.checked_add(base);
    assert!(shifted.is_some(), "Creo section offset overflow");
    if let Some(shifted) = shifted {
        *offset = shifted;
    }
}

#[cfg(test)]
mod test_support;
