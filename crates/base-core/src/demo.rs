//! Switches for the scripts in `dev/`: a page opened on its own, a made-up
//! network, a shorter wait. They stand in for what a nested session lacks, a
//! pointer or a second person, and for states nobody should cause on a real
//! computer to take a picture.

use std::ffi::OsString;

/// The value of the switch `name`, in a session a harness started
/// (`PSTR_SESSION`, dev/private-session.sh) and nowhere else: a variable left
/// behind in the user's own session changes nothing. Empty counts as unset.
///
/// Not for `POSTURE_DRY_SESSION`, which keeps a test from logging the user
/// out and so has to hold without the marker.
pub fn var(name: &str) -> Option<String> {
    var_in(&|name| std::env::var_os(name), name)
}

fn var_in(lookup: &dyn Fn(&str) -> Option<OsString>, name: &str) -> Option<String> {
    lookup("PSTR_SESSION").filter(|v| !v.is_empty())?;
    lookup(name)?.into_string().ok().filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_works_in_a_harness_alone() {
        let harness = |name: &str| match name {
            "PSTR_SESSION" => Some("/tmp/pstr-1".into()),
            "ON" => Some("1".into()),
            "EMPTY" => Some("".into()),
            _ => None,
        };
        assert_eq!(var_in(&harness, "ON").as_deref(), Some("1"));
        assert_eq!(var_in(&harness, "EMPTY"), None);
        assert_eq!(var_in(&harness, "UNSET"), None);

        let real = |name: &str| (name == "ON").then(|| "1".into());
        assert_eq!(var_in(&real, "ON"), None);
    }
}
