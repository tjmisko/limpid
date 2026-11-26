use crate::paths::Paths;
use std::{io, path::PathBuf};

pub const MIN: f32 = 0.5;
pub const MAX: f32 = 2.0;

const DEFAULT_KEY: &str = "default";
const FILE_KEY: &str = "file";

fn usable(zoom: f32) -> bool {
    zoom.is_finite() && (MIN..=MAX).contains(&zoom)
}

pub fn zoom_file(paths: &Paths) -> Option<PathBuf> {
    Some(paths.data_dir()?.join("zoom"))
}

/// The remembered zoom for pages with no entry of their own, or `None` when
/// there is no usable one.
pub fn load_default(paths: &Paths) -> Option<f32> {
    let text = std::fs::read_to_string(zoom_file(paths)?).ok()?;
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('\t')?;
        if key != DEFAULT_KEY {
            return None;
        }
        value
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|zoom| usable(*zoom))
    })
}

/// Write the default zoom, keeping any `file` lines already in the state file.
pub fn save_default(paths: &Paths, zoom: f32) -> io::Result<()> {
    let Some(file) = zoom_file(paths) else {
        return Ok(());
    };
    let Some(dir) = file.parent() else {
        return Ok(());
    };
    let mut text = format!("{DEFAULT_KEY}\t{zoom:.2}\n");
    if let Ok(existing) = std::fs::read_to_string(&file) {
        for line in existing.lines() {
            if line.split('\t').next() == Some(FILE_KEY) {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    std::fs::create_dir_all(dir)?;
    let temporary = dir.join(format!(".zoom-{}", std::process::id()));
    std::fs::write(&temporary, text)?;
    std::fs::rename(temporary, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("limpid-zoom-{name}-{}", std::process::id()));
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

    fn write_state(paths: &Paths, text: &str) {
        let file = zoom_file(paths).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    #[test]
    fn should_load_what_was_saved_when_round_tripping() {
        let dir = scratch("round");
        let paths = paths(&dir);
        save_default(&paths, 1.4).unwrap();
        assert_eq!(load_default(&paths), Some(1.4));
        assert_eq!(
            std::fs::read_to_string(zoom_file(&paths).unwrap()).unwrap(),
            "default\t1.40\n"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_load_none_when_the_file_is_missing() {
        let dir = scratch("missing");
        assert_eq!(load_default(&paths(&dir)), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_load_none_when_the_value_is_unusable() {
        let dir = scratch("garbage");
        let paths = paths(&dir);
        for text in [
            "default\tabc\n",
            "default\t\n",
            "default\t0.4\n",
            "default\t2.01\n",
            "default\tNaN\n",
            "default\tinf\n",
            "default\t-1\n",
            "default\n",
            "",
        ] {
            write_state(&paths, text);
            assert_eq!(load_default(&paths), None, "{text:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_ignore_unknown_and_malformed_lines_when_loading() {
        let dir = scratch("unknown");
        let paths = paths(&dir);
        write_state(
            &paths,
            "future\t3\nfile\t1.8\t/a.md\nnonsense\ndefault\t1.25\n",
        );
        assert_eq!(load_default(&paths), Some(1.25));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_preserve_file_lines_when_saving() {
        let dir = scratch("preserve");
        let paths = paths(&dir);
        write_state(
            &paths,
            "default\t1.00\nfile\t1.80\t/a b.md\nfile\t0.70\t/c.md\n",
        );
        save_default(&paths, 1.5).unwrap();
        assert_eq!(
            std::fs::read_to_string(zoom_file(&paths).unwrap()).unwrap(),
            "default\t1.50\nfile\t1.80\t/a b.md\nfile\t0.70\t/c.md\n"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_do_nothing_when_there_is_no_data_dir() {
        let paths = Paths::default();
        assert_eq!(load_default(&paths), None);
        assert!(save_default(&paths, 1.5).is_ok());
    }
}
