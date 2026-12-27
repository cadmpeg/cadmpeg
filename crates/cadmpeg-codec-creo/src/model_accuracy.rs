// SPDX-License-Identifier: Apache-2.0
//! The relative part accuracy in binary and ASCII basic data.

use cadmpeg_ir::scalar::PositiveReal;

use crate::legacy::Persistence;

const OWNER: &str = "Sld_BasicData";

/// The accuracy of the stored geometry in the source length unit: the
/// relative accuracy `rel_part_eps` times the part size `max_part_size`.
///
/// A nonzero `fixed_model_eps` has no reading, so it states no accuracy.
pub(crate) fn from_text(persistence: &Persistence) -> Option<PositiveReal> {
    let mut owners = persistence
        .objects
        .iter()
        .filter(|object| object.name == OWNER);
    let owner = owners.next()?;
    owners.next().is_none().then_some(())?;
    let real = |name| {
        persistence
            .unique_real_scalar(owner.offset, name)
            .and_then(PositiveReal::new)
    };
    let relative = real("rel_part_eps").filter(|relative| relative.get() < 1.0)?;
    let size = real("max_part_size")?;
    let fixed = persistence
        .integer_values
        .rows
        .iter()
        .filter(|record| record.parent == Some(owner.offset) && record.name == "fixed_model_eps")
        .any(|record| record.payload.scalar() != Some(&0));
    (!fixed).then_some(())?;
    PositiveReal::new(relative.get() * size.get())
}

pub(crate) fn from_binary<'a>(
    sections: impl IntoIterator<Item = &'a [u8]>,
) -> Option<PositiveReal> {
    let mut sections = sections.into_iter();
    let section = sections.next()?.strip_prefix(b"#BasBasData\n")?;
    sections.next().is_none().then_some(())?;
    section.strip_prefix(b"\xe0\x00Sld_BasBasData\0\xe3")?;
    let field = |label: &[u8]| {
        let mut hits = cadmpeg_core::bytes::find_iter(section, label);
        let offset = hits.next()?.checked_add(label.len())?;
        hits.next().is_none().then_some(())?;
        Some(offset)
    };
    let real = |label: &[u8]| {
        let offset = field(label)?;
        let mut view = cadmpeg_core::decode::View::over_retained(section);
        view.seek(offset)?;
        let head = view.u8()?;
        let value = crate::scalar::frame_scalar(head, &mut view)?;
        (view.u8()? == crate::psb::token::NAMED_RECORD).then_some(value)
    };
    let relative = PositiveReal::new(real(b"\xe0\x02rel_part_eps\0")?)?;
    (relative.get() < 1.0).then_some(())?;
    let size = PositiveReal::new(real(b"\xe0\x02max_part_size\0")?)?;
    let offset = field(b"\xe0\x01fixed_model_eps\0")?;
    let mut view = cadmpeg_core::decode::View::over_retained(section);
    view.seek(offset)?;
    (crate::psb::compact(&mut view)? == 0 && view.u8()? == crate::psb::token::NAMED_RECORD)
        .then_some(())?;
    PositiveReal::new(relative.get() * size.get())
}

#[cfg(test)]
mod tests {
    use super::{from_binary, from_text};
    use cadmpeg_ir::scalar::PositiveReal;

    const EPS_PRODUCT: f64 = 1.0e-15;
    /// `rel_part_eps` 0.125 and `max_part_size` 2.
    const STATED: &str = "@rel_part_eps 2 2\n1 2 3FC\n@max_part_size 3 2\n1 3 4\n";

    fn accuracy(fields: &str) -> Option<f64> {
        let text = format!("@Sld_BasicData 1 0\n0 1 ->\n{fields}");
        let persistence = crate::legacy::scan(text.as_bytes(), std::iter::once(0..text.len()))
            .expect("text scans");
        from_text(&persistence).map(PositiveReal::get)
    }

    #[test]
    fn accuracy_is_the_relative_accuracy_times_the_part_size() {
        for fixed in ["", "@fixed_model_eps 4 1\n1 4 0\n"] {
            let stated = accuracy(&format!("{STATED}{fixed}")).expect("stated accuracy");
            assert!((stated - 0.25).abs() <= EPS_PRODUCT);
        }
    }

    #[test]
    fn an_incomplete_or_fixed_record_states_no_accuracy() {
        for fields in [
            "@rel_part_eps 2 2\n1 2 3FC\n".to_owned(),
            "@max_part_size 3 2\n1 3 4\n".to_owned(),
            "@rel_part_eps 2 2\n1 2 3FC\n@max_part_size 3 2\n1 3 0\n".to_owned(),
            "@rel_part_eps 2 2\n1 2 3FF\n@max_part_size 3 2\n1 3 4\n".to_owned(),
            format!("{STATED}@fixed_model_eps 4 1\n1 4 1\n"),
            format!("{STATED}1 3 4\n"),
        ] {
            assert_eq!(accuracy(&fields), None, "{fields}");
        }
    }
    fn binary_fields(fixed: u8) -> Vec<u8> {
        let mut bytes = b"#BasBasData\n\xe0\x00Sld_BasBasData\0\xe3\xe0\x02rel_part_eps\0".to_vec();
        bytes.extend_from_slice(&[0x28, 0xc0, 0, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(b"\xe0\x02model_eps\0\x18\xe0\x01fixed_model_eps\0");
        bytes.push(fixed);
        bytes.extend_from_slice(b"\xe0\x02max_part_size\0");
        bytes.extend_from_slice(&[0x2d, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(b"\xe0\x01part_type\0\x01");
        bytes
    }

    #[test]
    fn binary_basic_data_reads_the_stored_relative_accuracy() {
        let bytes = binary_fields(0);
        assert_eq!(
            from_binary([bytes.as_slice()]).map(PositiveReal::get),
            Some(0.25)
        );
    }

    #[test]
    fn binary_accuracy_requires_one_complete_relative_record() {
        let bytes = binary_fields(0);
        let fixed = binary_fields(1);
        assert_eq!(from_binary([fixed.as_slice()]), None);
        assert_eq!(from_binary([bytes.as_slice(), bytes.as_slice()]), None);
        for end in 0..bytes.len().saturating_sub(b"\xe0\x01part_type\0\x01".len()) {
            assert_eq!(
                from_binary([bytes.get(..end).expect("bounded prefix")]),
                None
            );
        }
        let duplicate = [bytes.as_slice(), b"\xe0\x02rel_part_eps\0\x18"].concat();
        assert_eq!(from_binary([duplicate.as_slice()]), None);
    }
}
