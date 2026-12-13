// Test helpers.
use std::path::PathBuf;

/// A fresh, empty directory under the system temp dir, unique per call.
pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "myc-test-{name}-{}-{:016x}",
        std::process::id(),
        crate::dns::random_u64()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}
