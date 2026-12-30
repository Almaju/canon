//! Texts side by side, as `canonc` is asked and answers.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Every package of canon-packages: its name, its version and the
/// names its root module declares (`just package-index`).
pub const CANON_PACKAGES: &str = include_str!("canon_packages.txt");

/// `texts` as `canonc` reads them side by side.
pub fn sheets<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    let sheet = |text: &str| format!("{}:{text}", text.len());
    texts.into_iter().map(sheet).collect()
}

/// The texts of `sheets`.
pub fn unbound(sheets: &str) -> Vec<&str> {
    texts(sheets).collect()
}

/// The texts of `sheets`, one after the other.
pub fn texts(mut sheets: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let (len, rest) = sheets.split_once(':')?;
        let (sheet, rest) = rest.split_at_checked(len.parse().ok()?)?;
        sheets = rest;
        Some(sheet)
    })
}

/// What an answer to `text` is kept under.
pub fn key(text: &str) -> String {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
