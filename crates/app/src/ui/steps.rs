//! The rule the menus share to move along their lists.

/// The place `step` away from `at` in a list of `count`, going round its ends; 0 when the
/// list is empty. Lists that stop at their ends do not use it.
pub(super) fn step_around(at: usize, step: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    (at as isize + step).rem_euclid(count as isize) as usize
}

#[cfg(test)]
mod tests {
    use super::step_around;

    #[test]
    fn a_step_goes_round_both_ends_of_a_list() {
        assert_eq!(step_around(0, 1, 3), 1);
        assert_eq!(step_around(2, 1, 3), 0);
        assert_eq!(step_around(2, -1, 3), 1);
        assert_eq!(step_around(0, -1, 3), 2);
        assert_eq!(step_around(1, 7, 3), 2);
        // A place left over from a longer list comes back into this one.
        assert_eq!(step_around(5, 1, 3), 0);
        assert_eq!(step_around(0, -1, 0), 0);
    }
}
