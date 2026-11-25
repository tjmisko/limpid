use std::{env, ffi::OsString, path::PathBuf};

pub const CONFIG_HOME: &str = "XDG_CONFIG_HOME";
pub const CACHE_HOME: &str = "XDG_CACHE_HOME";
pub const DATA_HOME: &str = "XDG_DATA_HOME";
pub const STATE_HOME: &str = "XDG_STATE_HOME";
pub const RUNTIME_DIR: &str = "XDG_RUNTIME_DIR";
pub const HOME: &str = "HOME";

pub fn config() -> Option<PathBuf> {
    resolve(CONFIG_HOME, ".config")
}

/// The directory holding `config.toml`, or `None` when no config root is set.
pub fn config_dir() -> Option<PathBuf> {
    config().map(|base| base.join("limpid"))
}

pub fn cache() -> Option<PathBuf> {
    resolve(CACHE_HOME, ".cache")
}

/// `$XDG_CACHE_HOME/limpid/math`, else `~/.cache/limpid/math`.
pub fn math() -> Option<PathBuf> {
    Some(cache()?.join("limpid").join("math"))
}

pub fn data() -> Option<PathBuf> {
    resolve(DATA_HOME, ".local/share")
}

pub fn runtime() -> Option<PathBuf> {
    nonempty(env::var_os(RUNTIME_DIR)).map(PathBuf::from)
}

pub fn home() -> Option<PathBuf> {
    nonempty(env::var_os(HOME)).map(PathBuf::from)
}

fn resolve(variable: &str, fallback: &str) -> Option<PathBuf> {
    nonempty(env::var_os(variable))
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(fallback)))
}

fn nonempty(value: Option<OsString>) -> Option<OsString> {
    value.filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    static SERIAL: Mutex<()> = Mutex::new(());
    const NAMES: [&str; 6] = [
        CONFIG_HOME,
        CACHE_HOME,
        DATA_HOME,
        STATE_HOME,
        RUNTIME_DIR,
        HOME,
    ];

    fn serial() -> MutexGuard<'static, ()> {
        SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    struct Env {
        saved: Vec<(&'static str, Option<OsString>)>,
    }

    impl Env {
        fn new() -> Self {
            let saved = NAMES
                .into_iter()
                .map(|name| (name, env::var_os(name)))
                .collect();
            for name in NAMES {
                unsafe { env::remove_var(name) };
            }
            Self { saved }
        }

        fn set(&self, name: &str, value: &str) {
            unsafe { env::set_var(name, value) };
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            for (name, value) in &self.saved {
                match value {
                    Some(value) => unsafe { env::set_var(name, value) },
                    None => unsafe { env::remove_var(name) },
                }
            }
        }
    }

    #[test]
    fn should_prefer_the_xdg_variable_when_it_is_set() {
        let _guard = serial();
        let env = Env::new();
        env.set(HOME, "/tmp/home");
        env.set(CONFIG_HOME, "/tmp/config");
        env.set(CACHE_HOME, "/tmp/cache");
        env.set(DATA_HOME, "/tmp/data");
        env.set(RUNTIME_DIR, "/tmp/runtime");
        assert_eq!(config(), Some(PathBuf::from("/tmp/config")));
        assert_eq!(cache(), Some(PathBuf::from("/tmp/cache")));
        assert_eq!(data(), Some(PathBuf::from("/tmp/data")));
        assert_eq!(runtime(), Some(PathBuf::from("/tmp/runtime")));
    }

    #[test]
    fn should_fall_back_to_home_when_the_xdg_variable_is_unset_or_empty() {
        let _guard = serial();
        let env = Env::new();
        env.set(HOME, "/tmp/home");
        assert_eq!(config(), Some(PathBuf::from("/tmp/home/.config")));
        assert_eq!(cache(), Some(PathBuf::from("/tmp/home/.cache")));
        assert_eq!(data(), Some(PathBuf::from("/tmp/home/.local/share")));
        env.set(CONFIG_HOME, "");
        env.set(CACHE_HOME, "");
        env.set(DATA_HOME, "");
        assert_eq!(config(), Some(PathBuf::from("/tmp/home/.config")));
        assert_eq!(cache(), Some(PathBuf::from("/tmp/home/.cache")));
        assert_eq!(data(), Some(PathBuf::from("/tmp/home/.local/share")));
    }

    #[test]
    fn should_return_none_when_neither_variable_is_set() {
        let _guard = serial();
        let _env = Env::new();
        assert_eq!(config(), None);
        assert_eq!(cache(), None);
        assert_eq!(data(), None);
        assert_eq!(runtime(), None);
        assert_eq!(home(), None);
    }
}
