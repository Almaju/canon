//! What the source and the core call the same thing.

/// What the source calls each thing, and what the compiler does.
const NAMES: [(&str, &str); 32] = [
    ("Above", "Gt"),
    ("Added", "Add"),
    ("AtLeast", "Ge"),
    ("AtMost", "Le"),
    ("Below", "Lt"),
    ("Both", "And"),
    ("Clock", "SystemClock"),
    ("Different", "Ne"),
    ("Disk", "Preopens"),
    ("Either", "Or"),
    ("Err_", "Err"),
    ("Errors", "Stderr"),
    ("Filtered", "Filter"),
    ("Input", "Stdin"),
    ("Inserted", "Insert"),
    ("Network", "IpNameLookup"),
    ("None_", "None"),
    ("Nothing", "Unit"),
    ("Ok_", "Ok"),
    ("Opposite", "Not"),
    ("Option_", "Option"),
    ("Order", "Ord"),
    ("Output", "Stdout"),
    ("Removed", "Remove"),
    ("Result_", "Result"),
    ("Reversed", "Reverse"),
    ("Same", "Eq"),
    ("Skipped", "Skip"),
    ("Some_", "Some"),
    ("Sorted", "Sort"),
    ("Taken", "Take"),
    ("Text", "String"),
];

/// The compiler's name for a type; a program's own `Eq` takes the place
/// that `Same` leaves.
pub fn name(written: &str) -> String {
    match written {
        "Order" | "Ord" => written.to_string(),
        _ => swapped(written).to_string(),
    }
}

/// The source's name for what the compiler calls `core`.
pub fn written(core: &str) -> &str {
    match core {
        "Order" => core,
        _ => swapped(core),
    }
}

fn swapped(name: &str) -> &str {
    let known = NAMES
        .iter()
        .find(|(new, core)| *new == name || *core == name);
    match known {
        Some((new, core)) if *new == name => core,
        Some((new, _)) => new,
        None => name,
    }
}
