//! The fake grid's flavours, as an `each_fake_flavour` stage test names them.

use sl_fake_grid::ImitatedGrid;

/// `flavour`'s name as `#[stage_test(each_fake_flavour)]` names its tests'
/// module (`second_life`, `open_sim`): what a test of each flavour appends to
/// its stage's name, so that each flavour's artifacts have a directory of
/// their own.
#[must_use]
pub const fn flavour_name(flavour: ImitatedGrid) -> &'static str {
    match flavour {
        ImitatedGrid::SecondLife => "second_life",
        ImitatedGrid::OpenSim => "open_sim",
    }
}

/// `name` with the flavour's name appended: the stage name of a test of each
/// fake flavour.
#[must_use]
pub fn flavoured(name: &str, flavour: ImitatedGrid) -> String {
    format!("{name}_{}", flavour_name(flavour))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_fake_grid::ImitatedGrid;

    use super::flavoured;

    /// Each flavour's stage name ends in the module its tests sit in.
    #[test]
    fn each_flavour_names_its_stage_apart() {
        assert_eq!(
            flavoured("record", ImitatedGrid::SecondLife),
            "record_second_life"
        );
        assert_eq!(
            flavoured("record", ImitatedGrid::OpenSim),
            "record_open_sim"
        );
    }
}
