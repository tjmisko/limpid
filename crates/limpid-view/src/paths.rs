use limpid_core::{math::Rendered, paths::Paths};
use std::path::{Path, PathBuf};

pub fn paths() -> Paths {
    Paths {
        home: limpid_platform::dirs::home(),
        config: limpid_platform::dirs::config(),
        cache: limpid_platform::dirs::cache(),
        data: limpid_platform::dirs::data(),
    }
}

pub fn cached_math(hash: &str) -> Option<Rendered> {
    limpid_core::math::cached(&paths(), hash)
}

/// `typed` with a leading `~` or `~/` replaced by `home`, as every path on the
/// `:` line is read. Nothing else is expanded.
pub fn expand_home(typed: &str, home: Option<&Path>) -> PathBuf {
    let Some(home) = home else {
        return PathBuf::from(typed);
    };
    if typed == "~" {
        return home.to_path_buf();
    }
    match typed.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(typed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_expand_only_a_leading_tilde_of_its_own() {
        let home = Path::new("/home/me");
        let expand = |typed| expand_home(typed, Some(home));
        assert_eq!(expand("~"), home);
        assert_eq!(expand("~/"), home);
        assert_eq!(expand("~/a b"), home.join("a b"));
        assert_eq!(expand("~you/a"), Path::new("~you/a"));
        assert_eq!(expand("a/~/b"), Path::new("a/~/b"));
        assert_eq!(expand("/x"), Path::new("/x"));
        assert_eq!(expand(""), Path::new(""));
        assert_eq!(expand_home("~/a", None), Path::new("~/a"));
    }
}
