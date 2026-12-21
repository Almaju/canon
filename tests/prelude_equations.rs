//! Exercise the exact solver used by build.rs, including rejected inputs.
#[path = "../src/synthesis/mod.rs"]
mod synthesis;
use synthesis::derive;

const SORT: &str = include_str!("../packages/canon/src/sort.eq");
const ORD: &str = include_str!("../packages/canon/src/ord.eq");

#[test]
fn the_bundle_runs_the_generated_programs() {
    let pkg = canon::loader::bundled_package("canon").unwrap();
    for (file, spec) in [("ord.can", ORD), ("sort.can", SORT)] {
        let generated = derive(spec).unwrap();
        assert_eq!(
            canon::loader::bundled_file(pkg, file).unwrap().source,
            generated
        );
        assert!(!generated.contains('@'));
        assert_eq!(canon::formatter::format(&generated).unwrap(), generated);
    }
}

#[test]
fn the_name_cannot_supply_a_missing_law() {
    for (line, expected) in [("Ascending", "missing direction"), ("Ties", "missing Ties")] {
        let spec = SORT
            .lines()
            .filter(|s| !s.contains(line))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(derive(&spec).unwrap_err().contains(expected));
    }
    assert!(derive(&SORT.replace("Ascending", "SomethingElse")).is_err());
}

#[test]
fn order_needs_a_unique_lawful_answer() {
    let int = ORD.split("\n\n").next().unwrap();
    let partial = int.replace("    Less = Int.1 -> Lt(Int.2)\n", "");
    assert!(derive(&partial).unwrap_err().contains("ambiguous"));
    let broken = int.replace("Int.1 -> Lt(Int.2)", "Int.2 -> Lt(Int.1)");
    assert!(derive(&broken).unwrap_err().contains("contradictory"));
    let ieee = int.replace("Int", "Float");
    let err = derive(&ieee).unwrap_err();
    assert!(err.contains("transitivity") && err.contains("NaN"), "{err}");
}

// Reuse the exact same grammar with a fresh name and the opposite
// direction. Run its emitted Canon with both code generators.
#[test]
fn changing_the_equation_changes_the_program() {
    let spec = SORT
        .replace("Sort", "Ranking")
        .replace("Ascending", "Descending");
    let code = derive(&spec).unwrap();
    let program = format!(
        r#"{code}
Stdout => Run {{
    List(1 * 3 * 2 * 1)
        -> Ranking
        -> Folded("" * (Int * String) => String {{ `{{String}}{{Int}}` }})
        -> Print(Stdout)
    Ok()
}}
"#
    );
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ranking");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.can"),
        canon::formatter::format(&program).unwrap(),
    )
    .unwrap();
    for reference in [false, true] {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_canon"));
        cmd.current_dir(&dir).args(["run", "main.can"]);
        if reference {
            cmd.env("CANON_REFERENCE", "1");
        } else {
            cmd.env_remove("CANON_REFERENCE");
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, b"3211\n");
    }
}
