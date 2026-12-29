//! The names of branches where there is little room.

/// `name` without its first parts, each up to a "/": as few as have to go for the rest to fit in
/// `room`. The last part stays, also where it does not fit.
pub fn end_that_fits(name: &str, room: f64, width: impl Fn(&str) -> f64) -> &str {
    let mut rest = name;
    while width(rest) > room
        && let Some((_, after)) = rest.split_once('/')
        && !after.is_empty()
    {
        rest = after;
    }
    rest
}

#[cfg(test)]
mod tests {
    use super::end_that_fits;

    #[test]
    fn the_front_of_a_name_goes_first_and_as_little_as_has_to() {
        // Ten points for each letter.
        let fits = |name, letters: u32| {
            let width = |text: &str| text.chars().count() as f64 * 10.0;
            end_that_fits(name, f64::from(letters) * 10.0, width)
        };
        let name = "feature/login/ui";
        assert_eq!(fits(name, 16), name);
        assert_eq!(fits(name, 15), "login/ui");
        assert_eq!(fits(name, 8), "login/ui");
        assert_eq!(fits(name, 7), "ui");
        assert_eq!(fits(name, 0), "ui", "the end is cut elsewhere");
        assert_eq!(fits("no-parts", 3), "no-parts");
        assert_eq!(fits("odd/", 1), "odd/");
        assert_eq!(fits("", 0), "");
    }
}
