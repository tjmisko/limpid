use limpid_core::{math::Rendered, paths::Paths};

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
