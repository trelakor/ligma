//! Files Ligma keeps, written so there's always a whole one to read

use std::path::Path;

/// Writes the file whole or not at all: into one beside it first, then over
/// it, so ending mid-write leaves what was there
pub fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let temp = path.with_extension("ligma-tmp");
    std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_found_cut_off() {
        let path = std::env::temp_dir().join(format!("ligma-whole-test-{}.json", std::process::id()));
        let text = "x".repeat(4 << 20);
        write(&path, &text).unwrap();
        let mut cut = 0;
        std::thread::scope(|scope| {
            let writing = scope.spawn(|| (0..40).for_each(|_| write(&path, &text).unwrap()));
            while !writing.is_finished() {
                cut += usize::from(std::fs::read(&path).is_ok_and(|found| found.len() != text.len()));
            }
        });
        let left = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
        let left = left.filter(|entry| entry.file_name().to_string_lossy().starts_with(&format!("ligma-whole-test-{}", std::process::id()))).count();
        let _ = std::fs::remove_file(&path);
        assert_eq!((cut, left), (0, 1));
    }
}
