//! The one function every name lookup goes through (spec 2.2).

/// Identity stub: exact match. The real normaliser (NFC, spaces, case,
/// prefixes) is deferred; see DESIGN.md §7.
pub fn normalise(s: &str) -> &str {
    s
}
