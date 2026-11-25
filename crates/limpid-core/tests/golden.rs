use limpid_core::paths::Paths;
use limpid_core::render::{self, RenderMode};

#[test]
fn basic_page_matches_reviewed_html() {
    // The golden stays reproducible whether optional grammars are installed.
    unsafe {
        std::env::set_var(
            limpid_platform::dirs::DATA_HOME,
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/no-grammars"),
        );
        // Point config at a missing directory so the golden uses built-in defaults.
        std::env::set_var(
            limpid_platform::dirs::CONFIG_HOME,
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/no-config"),
        );
    }
    let paths = Paths {
        home: limpid_platform::dirs::home(),
        config: limpid_platform::dirs::config(),
        cache: limpid_platform::dirs::cache(),
        data: limpid_platform::dirs::data(),
    };
    let source = include_str!("golden/basic.md");
    let rendered = render::render_with_paths(
        source,
        RenderMode::File,
        &limpid_core::settings::Questions::default().headings,
        &paths,
    );
    let actual = render::page_with_paths(&rendered, "", &paths);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/basic.html"),
            &actual,
        )
        .unwrap();
        return;
    }
    let expected = include_str!("golden/basic.html");
    if actual != expected {
        let index = actual
            .bytes()
            .zip(expected.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or(actual.len().min(expected.len()));
        panic!(
            "first difference at byte {index}: actual {:?}, expected {:?}",
            &actual[index..actual.len().min(index + 150)],
            &expected[index..expected.len().min(index + 150)]
        );
    }
}
