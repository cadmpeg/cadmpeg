// SPDX-License-Identifier: Apache-2.0
//! The part accuracy that `Sld_BasicData` states.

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

#[cfg(test)]
mod tests {
    use super::from_text;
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
}
