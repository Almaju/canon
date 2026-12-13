//! Links the components a project ships into its program. A package
//! may carry, beside the WIT its bindings import (`wit/`), components
//! that export it (`components/*.wasm`): `plug` instantiates each one
//! the program imports and wires its exports in, so the built `.wasm`
//! needs no host for that interface. The rest stay imports.

use std::fs;
use std::path::Path;

use wasm_compose::composer::ComponentComposer;
use wasm_compose::config::Config;

/// `program` with every component the project at `project_root` and its
/// dependencies ship plugged into its imports; `program` itself when
/// there are none.
pub fn plug(program: Vec<u8>, project_root: &Path) -> Result<Vec<u8>, String> {
    let imports = names(&program, false);
    let mut components = Vec::new();
    for path in crate::install::components(project_root) {
        let bytes =
            fs::read(&path).map_err(|e| format!("could not read `{}`: {e}", path.display()))?;
        if names(&bytes, true).iter().any(|n| imports.contains(n)) {
            components.push(path);
        }
    }
    if components.is_empty() {
        return Ok(program);
    }
    let dir = std::env::temp_dir().join(format!("canon-compose-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|e| format!("could not create `{}`: {e}", dir.display()))?;
    let root = dir.join("program.wasm");
    fs::write(&root, &program).map_err(|e| format!("could not write `{}`: {e}", root.display()))?;
    let config = Config {
        definitions: components,
        ..Default::default()
    };
    let composed = ComponentComposer::new(&root, &config)
        .compose()
        .map_err(|e| format!("could not link the project's components: {e:#}"));
    let _ = fs::remove_dir_all(&dir);
    composed
}

/// The names a component imports, or with `exports` the names it
/// exports, at its outermost level.
fn names(component: &[u8], exports: bool) -> Vec<String> {
    use wasmparser::{Parser, Payload};
    let mut out = Vec::new();
    let mut depth = 0;
    for payload in Parser::new(0).parse_all(component).flatten() {
        match payload {
            Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => depth += 1,
            Payload::End(_) => depth -= 1,
            Payload::ComponentImportSection(s) if depth == 0 && !exports => {
                out.extend(s.into_iter().flatten().map(|i| i.name.name.to_string()));
            }
            Payload::ComponentExportSection(s) if depth == 0 && exports => {
                out.extend(s.into_iter().flatten().map(|e| e.name.name.to_string()));
            }
            _ => {}
        }
    }
    out
}
