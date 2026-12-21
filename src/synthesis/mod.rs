//! Closed build-time fragments for the prelude. An unsupported or
//! underdetermined specification must never turn into a default body.
mod finite;
mod lists;
mod order;
mod search;
mod words;

fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_uppercase()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

pub fn derive(source: &str) -> Result<String, String> {
    let source = source.replace("\r\n", "\n");
    let raw = if source.starts_with("<T: Ord>") {
        lists::derive(&source)?
    } else {
        finite::derive(&source)?
    };
    crate::formatter::format(&raw).map_err(|e| format!("invalid synthesized Canon: {e:?}"))
}
