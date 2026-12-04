/*! Spec 2.2: when two names are the same name. Names from the data and from the input are compared in one canonical form, a `NormalizedName`: data names become index keys when the core builds its tables, input names are normalised by the edge before the core looks them up.

Spec steps: NFC, trim and collapse spaces, ignore case, drop one leading prefix. NFC is not computed: the spec promises data names are NFC and input names differ from them only by prefix, case and spacing, and lowercasing a precomposed Vietnamese letter gives a precomposed letter.
*/

/// A name in canonical form, owned. Only `From<&str>` makes one, by normalising, so a lookup or an index that takes a `NormalizedName` cannot be handed a raw name.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct NormalizedName(String);

impl NormalizedName {
    pub fn as_str(&self) -> &str {
        let NormalizedName(s) = self;
        s
    }
}

/// `"  Q. 1 "` → `"1"`, `"TP  Hồ Chí Minh"` → `"hồ chí minh"`.
impl From<&str> for NormalizedName {
    fn from(raw: &str) -> NormalizedName {
        NormalizedName(normalize(raw))
    }
}

/// The spec's prefixes, lowercased. A prefix counts only when `.`, a space, or `. ` follows it, which also makes the list unambiguous (`q` vs `quận`, `x` vs `xã`), so the first match wins.
const PREFIXES: [&str; 15] =
    ["tỉnh", "thành phố", "tp", "quận", "q", "huyện", "h", "thị xã", "tx", "phường", "p", "xã", "x", "thị trấn", "tt"];

/** One pass with two states, a space pending or not: leading and trailing whitespace never reach the name, and a run inside becomes one space. Then at most one prefix is cut from the front.
 */
fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space_pending = false; // whitespace was skipped after a character: one space is owed before the next
    for c in s.chars() {
        let is_space = c.is_whitespace();
        match (is_space, space_pending) {
            (true, _) => {
                space_pending = !out.is_empty(); // leading whitespace owes nothing
                continue;
            }
            (false, true) => {
                out.push(' ');
                space_pending = false;
            }
            (false, false) => {}
        }
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else {
            out.extend(c.to_lowercase());
        }
    }
    let cut = prefix_len(&out);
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
            assert_eq!(NormalizedName::from(*n).as_str(), want, "{n:?}");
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
        assert_ne!(NormalizedName::from("HCM"), NormalizedName::from("Hồ Chí Minh"));
    }

    #[test]
    fn a_prefix_needs_a_delimiter() {
        assert_eq!(NormalizedName::from("Xuân Lộc").as_str(), "xuân lộc", "x, then a letter");
        assert_eq!(NormalizedName::from("Hà Nội").as_str(), "hà nội");
        assert_eq!(NormalizedName::from("Huế").as_str(), "huế");
        assert_eq!(NormalizedName::from("Tân Phú").as_str(), "tân phú");
    }

    #[test]
    fn only_one_prefix_and_never_the_whole_name() {
        assert_eq!(NormalizedName::from("Phường P. 12").as_str(), "p. 12");
        assert_eq!(NormalizedName::from("Q.").as_str(), "q.");
        assert_eq!(NormalizedName::from("Q").as_str(), "q");
        assert_eq!(NormalizedName::from("   ").as_str(), "");
    }
}
