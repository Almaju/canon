//! What a packed program is read back as.

use canon::packed::{packed, unpacked};

/// The prelude holds every shape a source writes, or nearly.
#[test]
fn a_program_is_packed_and_read_back() {
    let prelude = canon::loader::bundled_package("canon").expect("the prelude");
    for file in prelude.files {
        for tree in [Some(file.tree), file.equations].into_iter().flatten() {
            assert_eq!(
                packed(&unpacked(tree)).as_deref(),
                Some(tree),
                "{}",
                file.path
            );
        }
    }
}
