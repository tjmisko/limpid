use crate::paths::Paths;
use std::{
    io,
    path::{Path, PathBuf},
};

pub const LIMIT: usize = 50;

const EXTENSIONS: &[&str] = &["md", "markdown", "mdown", "mkdn", "html", "htm"];

pub fn is_openable(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

pub fn recent_file(paths: &Paths) -> Option<PathBuf> {
    Some(paths.data_dir()?.join("recent"))
}

pub fn load(paths: &Paths) -> Vec<PathBuf> {
    let Some(path) = recent_file(paths) else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .filter(|path| is_openable(path) && path.is_file())
        .take(LIMIT)
        .collect()
}

pub fn record(paths: &Paths, path: &Path) -> io::Result<()> {
    if !is_openable(path) || !path.is_file() {
        return Ok(());
    }
    let path = path.canonicalize()?;
    let mut recent = load(paths);
    recent.retain(|candidate| candidate != &path);
    recent.insert(0, path);
    recent.truncate(LIMIT);
    let Some(file) = recent_file(paths) else {
        return Ok(());
    };
    let Some(dir) = file.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(dir)?;
    let temporary = dir.join(format!(".recent-{}", std::process::id()));
    let mut text = String::new();
    for path in &recent {
        text.push_str(&path.to_string_lossy());
        text.push('\n');
    }
    std::fs::write(&temporary, text)?;
    std::fs::rename(temporary, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("limpid-recent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn paths(dir: &Path) -> Paths {
        Paths {
            data: Some(dir.to_path_buf()),
            ..Paths::default()
        }
    }

    fn page(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, "x").unwrap();
        path.canonicalize().unwrap()
    }

    #[test]
    fn should_recognise_only_document_extensions() {
        for name in [
            "a.md",
            "a.MD",
            "a.markdown",
            "a.mdown",
            "a.mkdn",
            "a.html",
            "a.HTM",
        ] {
            assert!(is_openable(Path::new(name)), "{name}");
        }
        for name in ["a.rs", "a.txt", "a", "a.htmlx"] {
            assert!(!is_openable(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn should_list_newest_first_and_remove_duplicates() {
        let dir = scratch("order");
        let paths = paths(&dir);
        let first = page(&dir, "first.md");
        let second = page(&dir, "second.html");
        record(&paths, &first).unwrap();
        record(&paths, &second).unwrap();
        record(&paths, &first).unwrap();
        assert_eq!(load(&paths), vec![first, second]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_ignore_files_that_are_gone_or_not_openable() {
        let dir = scratch("filter");
        let paths = paths(&dir);
        let markdown = page(&dir, "page.md");
        let other = page(&dir, "other.txt");
        let file = recent_file(&paths).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            file,
            format!(
                "{}\n{}\n{}",
                markdown.display(),
                other.display(),
                markdown.display()
            ),
        )
        .unwrap();
        std::fs::remove_file(&markdown).unwrap();
        assert!(load(&paths).is_empty());
        record(&paths, &other).unwrap();
        assert!(load(&paths).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_keep_no_more_than_the_limit() {
        let dir = scratch("limit");
        let paths = paths(&dir);
        for at in 0..(LIMIT + 5) {
            let path = page(&dir, &format!("{at}.md"));
            record(&paths, &path).unwrap();
        }
        assert_eq!(load(&paths).len(), LIMIT);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
