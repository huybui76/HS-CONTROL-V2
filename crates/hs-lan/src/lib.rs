//! `hs-lan`: scaffold only, implemented in a later phase.

/// Crate name, used by smoke tests and diagnostics.
pub const CRATE_NAME: &str = "hs-lan";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        assert_eq!(CRATE_NAME, "hs-lan");
    }
}
