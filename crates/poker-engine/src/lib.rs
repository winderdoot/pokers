//! Pure-Rust poker engine (cards, hand evaluation, table/betting rules, bots, and simulation).
//!
//! Currently a minimal stub while the initial Slint UI prototype is being explored.

/// Placeholder version helper for workspace sanity checks.
pub fn engine_name() -> &'static str {
    "poker-engine"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_name_is_defined() {
        assert_eq!(engine_name(), "poker-engine");
    }
}
