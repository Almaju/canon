//! What a packed program is read back as.

use canon::packed::{packed, unpacked};

/// The prelude holds every shape a source writes, or nearly.
#[test]
fn a_program_is_packed_and_read_back() {
    for file in canon::prelude::files() {
        let told = canon::prelude::told(file);
        for tree in [Some(&told.laws), told.found.as_ref()]
            .into_iter()
            .flatten()
        {
            assert_eq!(
                packed(&unpacked(tree)).as_ref(),
                Some(tree),
                "{}",
                file.path
            );
        }
    }
}
