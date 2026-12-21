//! Build-time experiment, limited to the prelude. The two equation
//! fragments are closed: unsupported observations are build errors.
mod lists;
mod order;
mod search;

pub fn derive(source: &str) -> Result<String, String> {
    let source = source.replace("\r\n", "\n");
    if source.starts_with('<') {
        lists::derive(&source)
    } else {
        order::derive(&source)
    }
}
