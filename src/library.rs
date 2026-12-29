//! What a library exports: the constructors declared at the top of its
//! `src/` as the functions of one WIT interface,
//! `canon:<package>/<package>` (docs/src/reference/packages.md § Using
//! a package without Canon).
//!
//! A constructor exports when its inputs and its result have a WIT
//! shape: a scalar, a string, a list, an option, a result, a product
//! (`record`), a union (`enum`, or `variant` where a variant carries a
//! payload) or a repetition (`tuple`); a newtype is its underlying type.
//! It is named after the type it constructs (`String * Style => Styled`
//! is `styled`), its inputs after their types; where that name is taken,
//! by a type of the interface or by another member of a constructor
//! family, after its inputs too (`styled-from-string-style`). One that
//! may block (it reaches a binding, or `Print`) is an
//! `async func`.
use crate::loader::LoadResult;

/// The interface of a library, as `canonc` writes it
/// (`canonc/src/shipping/library.can`).
pub struct Library {
    pub(crate) package: String,
    /// Constructors left out, each with why.
    pub skipped: Vec<String>,
    pub(crate) wit: String,
}

impl Library {
    /// The library `loaded`, of the folder `package`. `Err` when that is no
    /// WIT name.
    pub fn new(loaded: &LoadResult, package: &str) -> Result<Library, String> {
        let is_word = |word: &str| {
            word.starts_with(|c: char| c.is_ascii_lowercase()) && { word.chars() }
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        };
        if !package.split('-').all(is_word) {
            return Err(format!(
                "`{package}` is no WIT package name: a library's folder is named in kebab-case"
            ));
        }
        let question = crate::codegen::question(loaded, package).ok_or("not packed")?;
        let answer = crate::codegen::canonc::said("library", question).ok_or("trapped")?;
        let (len, rest) = answer.split_once(':').ok_or("no answer")?;
        let (skipped, rest) = rest.split_at(len.parse().map_err(|_| "no answer")?);
        let (_, wit) = rest.split_once(':').ok_or("no answer")?;
        Ok(Library {
            package: package.to_string(),
            skipped: skipped.lines().map(str::to_string).collect(),
            wit: wit.to_string(),
        })
    }
}
