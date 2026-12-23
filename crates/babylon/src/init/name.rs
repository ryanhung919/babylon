//! Which names a project may have: one that is valid as a folder, as a
//! Python, npm and Cargo package, and as a GitHub repository. A profile may
//! refuse more, in a step of its own.

const LONGEST: usize = 64;

/// That `name` cannot be a project's name, for `reason`.
pub fn refusal(name: &str, reason: &str) -> String {
    format!("`{name}` cannot be a project's name: {reason}")
}

/// Says why `name` cannot be a project's name, if it cannot.
pub fn check(name: &str) -> Result<(), String> {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    let (Some(first), Some(last)) = (name.chars().next(), name.chars().last()) else {
        return Err("it is empty".to_string());
    };
    if !name.chars().all(allowed) {
        return Err("it may hold only lowercase ASCII letters, digits, `-` and `_`".to_string());
    }
    if !first.is_ascii_lowercase() {
        return Err("it must start with a letter".to_string());
    }
    if !last.is_ascii_alphanumeric() {
        return Err("it must end with a letter or a digit".to_string());
    }
    if name.len() > LONGEST {
        return Err(format!("it is longer than {LONGEST} characters"));
    }
    Ok(())
}
