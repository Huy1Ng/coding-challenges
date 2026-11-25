/*! The one function every name lookup goes through (spec 2.2).

Spec steps: NFC, trim and collapse spaces, ignore case, drop one leading prefix. NFC is not computed: the spec promises data names are NFC and input names differ from them only by prefix, case and spacing, and lowercasing a precomposed Vietnamese letter gives a precomposed letter.
*/

/// The spec's prefixes, lowercased. A prefix counts only when `.`, a space, or `. ` follows it, which also makes the list unambiguous (`q` vs `quận`, `x` vs `xã`), so the first match wins.
const PREFIXES: [&str; 15] =
    ["tỉnh", "thành phố", "tp", "quận", "q", "huyện", "h", "thị xã", "tx", "phường", "p", "xã", "x", "thị trấn", "tt"];

/// `"  Q. 1 "` → `"1"`, `"TP  Hồ Chí Minh"` → `"hồ chí minh"`. Allocates: for the loader, which builds the keys. Input names go through `Scratch`.
pub fn normalise(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    normalise_into(s, &mut out);
    out
}

/** Reused buffers for input names, owned by the `Engine` for the whole run, so a lookup allocates nothing in steady state.

A name longer than a buffer is not cut: the `String` grows to fit, once per new longest name. It never grows past the longest name in the input, which is never longer than its input line. Two buffers, because comparing two names needs both at once.
*/
#[derive(Default)]
pub struct Scratch {
    a: String,
    b: String,
}

impl Scratch {
    /// One normalised name, valid until the next call.
    pub fn one(&mut self, s: &str) -> &str {
        normalise_into(s, &mut self.a)
    }

    /// Whether two names are the same name.
    pub fn same(&mut self, x: &str, y: &str) -> bool {
        normalise_into(x, &mut self.a) == normalise_into(y, &mut self.b)
    }
}

/** Writes the normalised name into `out` (cleared first), so a caller with a reused buffer allocates nothing.

One pass with two states, in a word or in a run of whitespace: leading and trailing whitespace never reach `out`, and a run inside becomes one space. Then at most one prefix is cut from the front.
*/
pub fn normalise_into<'b>(s: &str, out: &'b mut String) -> &'b str {
    out.clear();
    let mut in_space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            in_space = !out.is_empty();
            continue;
        }
        if in_space {
            out.push(' ');
            in_space = false;
        }
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else {
            out.extend(c.to_lowercase());
        }
    }
    let cut = prefix_len(out);
    out.drain(..cut);
    out
}

/// Bytes of the leading prefix and its delimiter, or 0. A prefix with nothing after it (`"q."`) is kept: it is the whole name.
fn prefix_len(name: &str) -> usize {
    PREFIXES
        .iter()
        .find_map(|p| {
            let rest = name.strip_prefix(p)?;
            let rest = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(['.', ' ']))?;
            (!rest.is_empty()).then(|| name.len() - rest.len())
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(names: &[&str], want: &str) {
        for n in names {
            assert_eq!(normalise(n), want, "{n:?}");
        }
    }

    #[test]
    fn spec_examples_are_one_name() {
        same(&["Quận 1", "Q.1", "Q. 1", "q 1", "  QUẬN   1 "], "1");
        same(
            &["Hồ Chí Minh", "TP Hồ Chí Minh", "TP.Hồ Chí Minh", "Thành phố  Hồ Chí Minh", "tp. hồ chí minh"],
            "hồ chí minh",
        );
        same(&["Thị xã Tân Uyên", "TX. Tân Uyên", "tx tân uyên"], "tân uyên");
        assert_ne!(normalise("HCM"), normalise("Hồ Chí Minh"));
    }

    #[test]
    fn a_prefix_needs_a_delimiter() {
        assert_eq!(normalise("Xuân Lộc"), "xuân lộc"); // x, then a letter
        assert_eq!(normalise("Hà Nội"), "hà nội");
        assert_eq!(normalise("Huế"), "huế");
        assert_eq!(normalise("Tân Phú"), "tân phú");
    }

    #[test]
    fn only_one_prefix_and_never_the_whole_name() {
        assert_eq!(normalise("Phường P. 12"), "p. 12");
        assert_eq!(normalise("Q."), "q.");
        assert_eq!(normalise("Q"), "q");
        assert_eq!(normalise("   "), "");
    }
}
