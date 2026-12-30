//! The components a project ships. A package may carry, beside the WIT its
//! bindings import (`wit/`), components that export it (`components/*.wasm`):
//! `canonc` links into a program each one that gives an interface it imports,
//! so the built `.wasm` needs no host for it. The rest stay imports.

use std::fs;
use std::path::PathBuf;

use wit_component::DecodedWasm;
use wit_parser::{Resolve, WorldItem, WorldKey};

use crate::checker::ruled;
use crate::reading::sheets;

/// What `canonc` links of the components at `paths`, for a program that
/// imports from `homes`: the sections that hold them, a sheet
/// each of what it takes and what it gives, and the WIT of both.
pub fn shipped(paths: &[PathBuf], homes: &str) -> Result<(Vec<u8>, String, Vec<String>), String> {
    let (mut sections, mut shipments, mut wits) = (Vec::new(), String::new(), Vec::new());
    for path in paths {
        let failed = |e: String| format!("could not read `{}`: {e}", path.display());
        let bytes = fs::read(path).map_err(|e| failed(e.to_string()))?;
        let decoded = wit_component::decode(&bytes).map_err(|e| failed(format!("{e:#}")))?;
        let DecodedWasm::Component(resolve, world) = &decoded else {
            continue;
        };
        let world = &resolve.worlds[*world];
        let given = named(resolve, world.exports.iter());
        if !given.iter().any(|home| homes.split(' ').any(|h| h == home)) {
            continue;
        }
        let taken = named(resolve, world.imports.iter()).join(" ");
        shipments += &sheets([&sheets([&taken[..], &given.join(" ")])[..]]);
        let packages = resolve.packages.iter().map(|(id, _)| id);
        let packages: Vec<_> = packages.filter(|id| *id != decoded.package()).collect();
        wits.extend(ruled::printed(resolve, &packages));
        sections.extend(section(bytes));
    }
    Ok((sections, shipments, wits))
}

/// The interfaces among `items`, by name.
fn named<'a>(
    resolve: &Resolve,
    items: impl Iterator<Item = (&'a WorldKey, &'a WorldItem)>,
) -> Vec<String> {
    let interfaces = items.filter(|(_, item)| matches!(item, WorldItem::Interface { .. }));
    interfaces
        .map(|(key, _)| resolve.name_world_key(key))
        .collect()
}

/// The section that holds `component` in another.
fn section(component: Vec<u8>) -> Vec<u8> {
    let mut out = vec![4];
    let mut size = component.len();
    while size > 127 {
        out.push(size as u8 | 128);
        size >>= 7;
    }
    out.push(size as u8);
    out.extend(component);
    out
}
