#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{read_reference_slot, MeshOperationFraming, MeshOperationRecords, MeshReference};
use crate::layout::mesh_operation_scope_prefix as prefix;
use crate::layout::mesh_plane_cut_scope_prefix as cut;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::feature::mesh_operation::{
    DesignMeshOperation, DesignMeshSettings,
};
use cadmpeg_ir::scalar::FiniteReal;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct MeshPlaneCutScope<'a> {
    pub(crate) prefix: &'a [u8],
    pub(crate) flag: Option<u8>,
    pub(crate) prefix_word: Option<u32>,
    pub(crate) mode: Option<u32>,
    pub(crate) matrix_count: Option<u32>,
    pub(crate) matrix: [Option<u64>; 16],
    pub(crate) fill: Option<u32>,
    pub(crate) side: Option<u8>,
    pub(crate) references: [Option<MeshReference<'a>>; 6],
    pub(crate) tail_word: Option<u32>,
    pub(crate) tail_byte: Option<u8>,
    pub(crate) framing: Option<MeshOperationFraming>,
}

impl MeshPlaneCutScope<'_> {
    pub(crate) fn operation(&self) -> Option<(u32, DesignMeshOperation)> {
        if self.framing.is_some() || self.prefix.iter().any(|byte| *byte != 0) {
            return None;
        }
        let [source, output, plane, output_geometry, input_geometry, repeated] = self.references;
        let source = source?.local()?;
        if repeated?.local() != Some(source) {
            return None;
        }
        let mut matrix = [FiniteReal::ZERO; 16];
        for (component, bits) in matrix.iter_mut().zip(self.matrix) {
            *component = FiniteReal::new(f64::from_bits(bits?))?;
        }
        let tail = [
            ("plane-cut-tail-word", self.tail_word?),
            ("plane-cut-tail-byte", u32::from(self.tail_byte?)),
        ];
        let operation = DesignMeshOperation {
            prefix_word: self.prefix_word,
            input_geometry: input_geometry?.local(),
            output_geometry: output_geometry?.local(),
            settings: DesignMeshSettings::PlaneCut {
                cut: self.mode?,
                matrix,
                fill: self.fill?,
                side: self.side?,
                plane_group: plane?.local(),
                output_group: output?.local(),
            },
            deviations: tail
                .into_iter()
                .filter(|(_, value)| *value != 0)
                .map(|(field, value)| (field.to_owned(), value))
                .collect(),
        };
        Some((source, operation))
    }
}

impl<'a> MeshOperationRecords<'a> {
    pub(crate) fn plane_cut_scope(
        &self,
        index: u32,
    ) -> Result<MeshPlaneCutScope<'a>, MeshOperationFraming> {
        let frame = self.record(
            index,
            "plane cut scope record",
            "E3EB3760-4362-48D6-ABF3-698B0C12C5A9",
            "90B8D2C6-05BB-4D0F-89EF-83AAC46CA1FF",
            "Fusion",
            Some(1),
        )?;
        Ok(read_scope(frame))
    }
}

pub(crate) fn read_scope(frame: View<'_>) -> MeshPlaneCutScope<'_> {
    let mut parsed = MeshPlaneCutScope {
        prefix: frame
            .window()
            .get(prefix::ZERO_RUN_9..frame.window().len().min(prefix::FLAG))
            .unwrap_or(&[]),
        flag: None,
        prefix_word: None,
        mode: None,
        matrix_count: None,
        matrix: [None; 16],
        fill: None,
        side: None,
        references: [None; 6],
        tail_word: None,
        tail_byte: None,
        framing: None,
    };
    let mut cursor = frame;
    let result = (|| {
        const MATRIX_LEN: usize = (cut::FILL_SELECTOR - cut::MATRIX) / 8;
        let at = frame
            .start()
            .checked_add(prefix::FLAG)
            .ok_or(MeshOperationFraming("plane cut prefix"))?;
        cursor
            .seek(at)
            .ok_or(MeshOperationFraming("plane cut prefix"))?;
        let flag = cursor.u8().ok_or(MeshOperationFraming("plane cut flag"))?;
        parsed.flag = Some(flag);
        match flag {
            0 => (),
            1 => {
                parsed.prefix_word = Some(
                    cursor
                        .u32_le()
                        .ok_or(MeshOperationFraming("plane cut prefix word"))?,
                );
            }
            _ => return Err(MeshOperationFraming("plane cut flag")),
        }
        parsed.mode = Some(
            cursor
                .u32_le()
                .ok_or(MeshOperationFraming("plane cut mode"))?,
        );
        let count = cursor
            .u32_le()
            .ok_or(MeshOperationFraming("plane cut matrix count"))?;
        parsed.matrix_count = Some(count);
        if usize::try_from(count).ok() != Some(MATRIX_LEN) {
            return Err(MeshOperationFraming("plane cut matrix count"));
        }
        for bits in &mut parsed.matrix {
            *bits = Some(
                cursor
                    .u64_le()
                    .ok_or(MeshOperationFraming("plane cut matrix component"))?,
            );
        }
        parsed.fill = Some(
            cursor
                .u32_le()
                .ok_or(MeshOperationFraming("plane cut fill"))?,
        );
        parsed.side = Some(cursor.u8().ok_or(MeshOperationFraming("plane cut side"))?);
        for reference in &mut parsed.references[..5] {
            *reference = Some(read_reference_slot(&mut cursor, "plane cut reference")?);
        }
        parsed.tail_word = Some(
            cursor
                .u32_le()
                .ok_or(MeshOperationFraming("plane cut tail word"))?,
        );
        parsed.references[5] = Some(read_reference_slot(&mut cursor, "plane cut reference")?);
        parsed.tail_byte = Some(
            cursor
                .u8()
                .ok_or(MeshOperationFraming("plane cut tail byte"))?,
        );
        Ok(())
    })();
    parsed.framing = result.err();
    parsed
}

#[cfg(test)]
mod tests;
