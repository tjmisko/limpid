use limpid_core::transport::{Handoff, Pick, Scheme, socket_path, view_socket_path};
use limpid_core::{paths::Paths, render, settings::Settings};
use limpid_platform::ipc;
use std::{
    error::Error,
    ffi::OsStr,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

fn main() {
    if let Err(error) = run() {
        eprintln!("limpid: {error}");
        std::process::exit(1);
    }
}

/// Which program shows a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Viewer {
    /// The native viewer: Markdown, standard input and agent pages.
    View,
    /// The WebKit host: HTML pages.
    Host,
}

impl Viewer {
    fn parse(name: &str) -> Result<Self, String> {
        match name {
            "view" | "native" => Ok(Self::View),
            "host" | "webkit" => Ok(Self::Host),
            other => Err(format!("unknown viewer {other:?}; use view or host")),
        }
    }

    fn program(self) -> &'static str {
        match self {
            Self::View => "limpid-view",
            Self::Host => "limpid-host",
        }
    }

    fn socket(self, runtime: &Path, scheme: Scheme) -> PathBuf {
        match self {
            Self::View => view_socket_path(runtime, scheme),
            Self::Host => socket_path(runtime, scheme),
        }
    }
}

/// What the target names, before any viewer is chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Stdin,
    Markdown(PathBuf),
    /// An HTML page; `sidecar` is the Markdown an agent page was rendered
    /// from, when it has one.
    Html {
        path: PathBuf,
        sidecar: Option<PathBuf>,
    },
}

impl Target {
    fn classify(target: &Path) -> Self {
        if target == Path::new("-") {
            return Self::Stdin;
        }
        if !is_html_path(target) {
            return Self::Markdown(target.to_path_buf());
        }
        Self::Html {
            path: target.to_path_buf(),
            sidecar: agent_sidecar(target),
        }
    }
}

/// `.html` or `.htm`, in any letter case.
fn is_html_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm")
        })
}

/// The Markdown beside an agent page: `<page>.md` next to `<page>.html` with
/// a `<page>.meta.json`, as `limpid-core <agent>` writes them. An exported
/// page that merely sits beside its source has no meta file and stays HTML.
fn agent_sidecar(page: &Path) -> Option<PathBuf> {
    let markdown = page.with_extension("md");
    let meta = page.with_extension("meta.json");
    (markdown.is_file() && meta.is_file()).then_some(markdown)
}

/// The viewer a target opens in, unless the user chose one. Choosing the
/// native viewer for HTML without a Markdown sidecar is an error: it has
/// nothing to show.
fn choose_viewer(target: &Target, forced: Option<Viewer>) -> Result<Viewer, String> {
    let host_unavailable = || {
        "limpid-host is built only on Linux; this HTML page has no Markdown beside it to open \
         in the native viewer"
            .to_owned()
    };
    match (target, forced) {
        (Target::Html { sidecar: None, .. }, Some(Viewer::View)) => {
            Err("the native viewer opens Markdown; this HTML page has no Markdown beside it".into())
        }
        (Target::Html { sidecar: None, .. }, _) if cfg!(not(target_os = "linux")) => {
            Err(host_unavailable())
        }
        (_, Some(viewer)) => Ok(viewer),
        (Target::Html { sidecar: None, .. }, None) => Ok(Viewer::Host),
        _ => Ok(Viewer::View),
    }
}

/// `limpid bridge serve`: the long-lived local hub plain `ssh` logins forward to.
fn paths() -> Paths {
    Paths {
        home: limpid_platform::dirs::home(),
        config: limpid_platform::dirs::config(),
        cache: limpid_platform::dirs::cache(),
        data: limpid_platform::dirs::data(),
    }
}

#[cfg(unix)]
fn bridge(arguments: &[std::ffi::OsString]) -> Result<(), Box<dyn Error>> {
    let limpid = std::env::current_exe()?;
    Ok(limpid_bridge::bridge_serve::run(
        arguments,
        &limpid,
        &paths(),
        limpid_platform::dirs::runtime().map(std::ffi::OsString::from),
    )?)
}

/// `limpid recover`: list or print feedback saved here but not on the remote.
#[cfg(unix)]
fn recover(arguments: &[std::ffi::OsString]) -> Result<(), Box<dyn Error>> {
    let arguments = arguments
        .iter()
        .map(|argument| {
            argument
                .to_str()
                .map(str::to_string)
                .ok_or_else(|| format!("argument {argument:?} is not valid text"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let base = paths().cache.ok_or("a cache directory is required")?;
    let cache = limpid_bridge::bridge_serve::cache_dir(&base)?;
    print!(
        "{}",
        limpid_bridge::bridge_recover::run(&arguments, &cache)?
    );
    Ok(())
}

/// The detached relay `limpid <agent page>` starts on a host with a route.
#[cfg(unix)]
fn bridge_relay() -> Result<(), Box<dyn Error>> {
    let route = limpid_bridge::bridge_relay::route_from_env(
        std::env::var_os(limpid_bridge::bridge_relay::SOCKET_ENV),
        std::env::var_os(limpid_bridge::bridge_relay::ROUTE_ENV),
    )?
    .ok_or("the bridge relay needs a route in its environment")?;
    Ok(limpid_bridge::bridge_relay::relay_main(&route)?)
}

/// Open an agent page through the login's bridge. The page opens on the
/// machine whose hub the login forwards; there is no local fallback on this host.
#[cfg(unix)]
fn open_through_bridge(
    target: &Target,
    route: &limpid_bridge::bridge_relay::RouteEnv,
) -> Result<(), Box<dyn Error>> {
    let Target::Html {
        path,
        sidecar: Some(_),
    } = target
    else {
        return Err(format!(
            "this login has a bridge to another machine through {}, which opens agent pages \
             only; {target:?} is not one. Use --out FILE to render it here instead",
            route.socket.display()
        )
        .into());
    };
    let page = limpid_bridge::bridge_relay::page_from_agent_files(path, &route.route)?;
    limpid_bridge::bridge_relay::open_through_relay(
        &std::env::current_exe()?,
        route,
        &page,
        limpid_bridge::bridge_relay::STATUS_TIMEOUT,
    )?;
    Ok(())
}

fn run() -> Result<(), Box<dyn Error>> {
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    match arguments.first().and_then(|arg| arg.to_str()) {
        #[cfg(unix)]
        Some("recover") => return recover(&arguments[1..]),
        #[cfg(unix)]
        Some("bridge") => return bridge(&arguments[1..]),
        #[cfg(unix)]
        Some("--bridge-relay") if arguments.len() == 1 => return bridge_relay(),
        _ => {}
    }
    let mut args = arguments.into_iter();
    let mut out = None;
    let mut target = None;
    let mut extra_targets = Vec::new();
    let mut turn_spec = None;
    let mut scheme = Scheme::Dark;
    let mut separate = false;
    let mut source_backed_flag = false;
    let mut forced_by_flag = None;
    let mut turns = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--out") => out = Some(args.next().ok_or("--out requires a file path")?),
            Some("--watch") => {}
            Some("--turns") if turns.is_some() => {
                return Err("--turns takes one turn index".into());
            }
            Some("--turns") => {
                turns = Some(args.next().ok_or("--turns requires a turn index path")?)
            }
            Some("--separate") => separate = true,
            Some("--source-backed") => source_backed_flag = true,
            Some("--dark") => scheme = Scheme::Dark,
            Some("--light") => scheme = Scheme::Light,
            Some("--viewer") => {
                let name = args.next().ok_or("--viewer requires view or host")?;
                forced_by_flag = Some(Viewer::parse(&name.to_string_lossy())?);
            }
            Some("--help" | "-h") => {
                println!(
                    "Usage: limpid bridge serve [--dark|--light]\n       limpid recover [--cache DIR] [--text NAME]\n       limpid [--out FILE] [--watch] [--separate] [--source-backed] [--viewer view|host] [--dark|--light] [<file.md | page.html | ->...]\n       limpid --turns INDEX [--dark|--light]\n       limpid with no target opens the recent-file picker; limpid DIR opens the picker over DIR alone; several targets open the first and fill the argument list (:args, :n, :N); --turns opens the picker over the responses in a turn index (limpid-core claude-index)"
                );
                return Ok(());
            }
            Some(value) if value.starts_with('-') && value != "-" => {
                return Err(format!("unknown option: {value}").into());
            }
            _ if target.is_none() => target = Some(arg),
            _ if target.as_deref() == Some(std::ffi::OsStr::new("codex"))
                && turn_spec.is_none() =>
            {
                turn_spec = Some(arg)
            }
            _ if target.as_deref() == Some(std::ffi::OsStr::new("codex")) => {
                return Err("codex takes one turn spec".into());
            }
            _ => extra_targets.push(arg),
        }
    }
    if let Some(index) = turns {
        if target.is_some() {
            return Err(
                "--turns opens a turn index, not a file target; use --help for usage".into(),
            );
        }
        if separate {
            return Err("--turns cannot be combined with --separate; use --help for usage".into());
        }
        if out.is_some() {
            return Err("--turns cannot be combined with --out; use --help for usage".into());
        }
        return open_turn_picker(scheme, Path::new(&index));
    }
    let mut target = match target {
        Some(target) => target,
        None if out.is_some() => return Err("missing target; use --help for usage".into()),
        // One window that shows the picker and becomes the page chosen.
        None if !separate && !bridged()? => {
            return open_picker(
                scheme,
                &Pick {
                    dir: std::env::current_dir().ok(),
                    ..Pick::default()
                },
            );
        }
        // A separate viewer or the bridge can only open a file: pick it here.
        None => match pick_file(scheme, None)? {
            Some(path) => path.into_os_string(),
            None => return Ok(()),
        },
    };
    // `limpid DIR`: the picker over that directory and nothing else.
    if target != "codex" && Path::new(&target).is_dir() {
        if out.is_some() {
            return Err("--out takes a file, not a directory".into());
        }
        if !extra_targets.is_empty() {
            return Err("a directory cannot be one of several targets".into());
        }
        let dir = Path::new(&target).canonicalize()?;
        if !separate && !bridged()? {
            return open_picker(
                scheme,
                &Pick {
                    dir: Some(dir),
                    dir_only: true,
                    ..Pick::default()
                },
            );
        }
        target = match pick_file(scheme, Some(&dir))? {
            Some(path) => path.into_os_string(),
            None => return Ok(()),
        };
    }
    let mut generated = false;
    if target == "codex" {
        let sibling = std::env::current_exe()?.with_file_name("limpid-core");
        let executable = if sibling.exists() {
            sibling
        } else {
            PathBuf::from("limpid-core")
        };
        let mut command = Command::new(executable);
        command.arg("codex");
        if let Some(spec) = turn_spec {
            command.arg(spec);
        }
        let output = command.output()?;
        if !output.status.success() {
            return Err(format!(
                "limpid-core codex: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into());
        }
        target = String::from_utf8(output.stdout)?.trim().into();
        generated = true;
    }
    let several = !extra_targets.is_empty();
    let args = if several {
        argument_list(&target, &extra_targets)?
    } else {
        Vec::new()
    };
    if several && out.is_some() {
        return Err("--out takes one target".into());
    }
    let classified = Target::classify(Path::new(&target));
    if let Some(out) = out {
        return export(&classified, Path::new(&out));
    }
    #[cfg(unix)]
    if let Some(route) = limpid_bridge::bridge_relay::route_for_process()? {
        if several {
            return Err("only one target can be opened over the bridge".into());
        }
        return open_through_bridge(&classified, &route);
    }
    // The environment is read only now: a bad value must not break --help
    // or --out, which never choose a viewer. A flag beats the environment.
    let forced = match forced_by_flag {
        Some(viewer) => Some(viewer),
        None => forced_from_environment(std::env::var("LIMPID_VIEWER").ok().as_deref())?,
    };
    let viewer = choose_viewer(&classified, forced)?;
    if several && viewer != Viewer::View {
        return Err("several targets need the native viewer (limpid-view)".into());
    }
    let source_backed =
        generated || source_backed_flag || !matches!(classified, Target::Html { .. });
    open(&Opening {
        target: classified,
        viewer,
        scheme,
        separate,
        source_backed,
        args,
    })
}

/// The argument list for `limpid a.md b.md c.md`: every target as an
/// absolute path, in the order given. Standard input cannot be one of them.
fn argument_list(
    first: &std::ffi::OsStr,
    rest: &[std::ffi::OsString],
) -> Result<Vec<PathBuf>, String> {
    std::iter::once(first)
        .chain(rest.iter().map(|arg| arg.as_os_str()))
        .map(|arg| {
            if arg == "-" {
                return Err("standard input cannot be one of several targets".to_owned());
            }
            let path = Path::new(arg);
            let absolute = std::path::absolute(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            Ok(absolute.canonicalize().unwrap_or(absolute))
        })
        .collect()
}

/// The viewer named by `LIMPID_VIEWER`; unset or empty names none.
fn forced_from_environment(value: Option<&str>) -> Result<Option<Viewer>, String> {
    match value {
        Some(name) if !name.is_empty() => Viewer::parse(name)
            .map(Some)
            .map_err(|error| format!("LIMPID_VIEWER: {error}")),
        _ => Ok(None),
    }
}

/// `--out`: write the rendered HTML page and open nothing.
fn export(target: &Target, out: &Path) -> Result<(), Box<dyn Error>> {
    let html = match target {
        Target::Html { path, .. } => std::fs::read_to_string(path)?,
        Target::Stdin => {
            let mut source = String::new();
            std::io::stdin().read_to_string(&mut source)?;
            render_markdown(&source)?
        }
        Target::Markdown(path) => render_markdown(&std::fs::read_to_string(path)?)?,
    };
    std::fs::write(out, html)?;
    Ok(())
}

fn render_markdown(source: &str) -> Result<String, Box<dyn Error>> {
    let paths = paths();
    let settings = match paths.config_dir() {
        Some(dir) => Settings::load_from(&dir)?,
        None => Settings::default(),
    };
    let rendered = render::render_with_paths(
        source,
        render::RenderMode::File,
        &settings.questions.headings,
        &paths,
    );
    Ok(render::page_with_paths(&rendered, "", &paths))
}

struct Opening {
    target: Target,
    viewer: Viewer,
    scheme: Scheme,
    separate: bool,
    source_backed: bool,
    /// Every target named, when there were several.
    args: Vec<PathBuf>,
}

/// Hand the page to its viewer, starting the viewer when it is not running.
fn open(opening: &Opening) -> Result<(), Box<dyn Error>> {
    let pane = std::env::var("WEZTERM_PANE").ok();
    let handoff = match opening.viewer {
        Viewer::View => view_handoff(opening, pane)?,
        Viewer::Host => host_handoff(opening, pane)?,
    };
    if opening.separate {
        let mut child = viewer_command(opening.viewer)?
            .arg("--separate")
            .arg(scheme_flag(opening.scheme))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| launch_error(opening.viewer, &error))?;
        let mut stdin = child.stdin.take().ok_or("viewer has no stdin")?;
        serde_json::to_writer(&mut stdin, &handoff)?;
        stdin.write_all(b"\n")?;
        return Ok(());
    }
    let runtime = limpid_platform::dirs::runtime_dir()?;
    let socket = opening.viewer.socket(&runtime, opening.scheme);
    let mut child = launch_viewer(opening.viewer, &socket, opening.scheme)?;
    wait_socket(opening.viewer, &socket, &mut child)?;
    limpid_core::transport::send(&socket, &handoff)?;
    Ok(())
}

/// Whether this process opens pages through the bridge to another machine.
fn bridged() -> Result<bool, Box<dyn Error>> {
    #[cfg(unix)]
    return Ok(limpid_bridge::bridge_relay::route_for_process()?.is_some());
    #[cfg(not(unix))]
    Ok(false)
}

/// `limpid` with no target: ask the native viewer, started if need be, for a
/// window with the picker over an empty page.
fn open_picker(scheme: Scheme, request: &Pick) -> Result<(), Box<dyn Error>> {
    let runtime = limpid_platform::dirs::runtime_dir()?;
    let socket = Viewer::View.socket(&runtime, scheme);
    let mut child = launch_viewer(Viewer::View, &socket, scheme)?;
    wait_socket(Viewer::View, &socket, &mut child)?;
    limpid_core::transport::send_pick(&socket, request)?;
    Ok(())
}

/// `limpid --turns INDEX`: a picker window over the responses in a turn
/// index. The index is read here first, so a missing or malformed file fails
/// before any viewer is started.
fn open_turn_picker(scheme: Scheme, index: &Path) -> Result<(), Box<dyn Error>> {
    limpid_core::turn_index::TurnIndex::load(index)?;
    if bridged()? {
        return Err("--turns cannot open over the bridge to another machine".into());
    }
    let index = std::path::absolute(index)?;
    let index = index.canonicalize().unwrap_or(index);
    open_picker(
        scheme,
        &Pick {
            turns: Some(index),
            ..Pick::default()
        },
    )
}

/// The picker in a process of its own, for a separate viewer or the bridge.
/// `dir` lists only the files under it (`limpid DIR`).
fn pick_file(scheme: Scheme, dir: Option<&Path>) -> Result<Option<PathBuf>, Box<dyn Error>> {
    let sibling = std::env::current_exe()?.with_file_name("limpid-view");
    let executable = if sibling.exists() {
        sibling
    } else {
        PathBuf::from("limpid-view")
    };
    let mut command = Command::new(executable);
    command.arg("--picker").arg(scheme_flag(scheme));
    if let Some(dir) = dir {
        command.arg("--picker-mode").arg("all").current_dir(dir);
    }
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "limpid-view is not installed; run install.sh".to_owned()
            } else {
                format!("could not start the picker: {error}")
            }
        })?;
    if !output.status.success() {
        return Err(format!("the picker exited with {}", output.status).into());
    }
    Ok(picked_path(&output.stdout))
}

fn picked_path(bytes: &[u8]) -> Option<PathBuf> {
    let chosen = String::from_utf8_lossy(bytes);
    chosen
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| PathBuf::from(line.trim_end_matches('\r')))
}

/// The native viewer reads the Markdown itself. A file named on the command
/// line is its own source; an agent page opens its sidecar Markdown and keeps
/// its replies beside it; standard input becomes a cached Markdown file.
fn view_handoff(opening: &Opening, pane: Option<String>) -> Result<Handoff, Box<dyn Error>> {
    let (path, source, source_hash) = match &opening.target {
        Target::Markdown(path) => {
            let bytes = std::fs::read(path)?;
            let path = path.canonicalize()?;
            (
                path.clone(),
                Some(path),
                Some(limpid_core::replies::source_hash(&bytes)),
            )
        }
        Target::Html {
            sidecar: Some(markdown),
            ..
        } => (markdown.canonicalize()?, None, None),
        Target::Html { sidecar: None, .. } => {
            return Err("the native viewer opens Markdown, not HTML".into());
        }
        Target::Stdin => {
            let mut source = Vec::new();
            std::io::stdin().read_to_end(&mut source)?;
            let cache = cache_dir()?;
            std::fs::create_dir_all(&cache)?;
            let path = cache.join(format!("stdin-{}.md", unique_suffix()?));
            std::fs::write(&path, source)?;
            let path = path.canonicalize()?;
            // Housekeeping must not stop the page from opening.
            if let Err(error) = prune_stdin_pages(&cache, &path, KEEP_STDIN_PAGES) {
                eprintln!("limpid: could not prune old stdin pages: {error}");
            }
            (path, None, None)
        }
    };
    Ok(Handoff {
        path,
        theme: opening.scheme,
        pane,
        source,
        source_hash,
        source_backed: opening.source_backed,
        args: opening.args.clone(),
        cwd: std::env::current_dir().ok(),
    })
}

/// The WebKit host shows an HTML page: the one named, or Markdown rendered
/// into the cache.
fn host_handoff(opening: &Opening, pane: Option<String>) -> Result<Handoff, Box<dyn Error>> {
    let (path, source, source_hash) = match &opening.target {
        Target::Html { path, .. } => (path.clone(), None, None),
        Target::Markdown(_) | Target::Stdin => {
            let (bytes, source_path) = match &opening.target {
                Target::Markdown(path) => (std::fs::read(path)?, Some(path.canonicalize()?)),
                _ => {
                    let mut bytes = Vec::new();
                    std::io::stdin().read_to_end(&mut bytes)?;
                    (bytes, None)
                }
            };
            let html = render_markdown(&String::from_utf8_lossy(&bytes))?;
            let cache = cache_dir()?;
            std::fs::create_dir_all(&cache)?;
            let path = cache.join(format!("page-{}.html", unique_suffix()?));
            std::fs::write(&path, render::externalize_assets(&html, &cache, &paths())?)?;
            let hash = source_path
                .as_ref()
                .map(|_| limpid_core::replies::source_hash(&bytes));
            (path, source_path, hash)
        }
    };
    Ok(Handoff {
        path: path.canonicalize()?,
        theme: opening.scheme,
        pane,
        source,
        source_hash,
        source_backed: opening.source_backed,
        args: Vec::new(),
        cwd: None,
    })
}

/// How many `stdin-*.md` pages stay in the cache.
const KEEP_STDIN_PAGES: usize = 50;

/// Delete all but the newest `keep` pages made from standard input. `preserve`
/// (the page just written) always stays, and a page with replies saved beside
/// it is the user's work: it stays too, and counts against `keep`.
fn prune_stdin_pages(cache: &Path, preserve: &Path, keep: usize) -> std::io::Result<()> {
    let mut pages = std::fs::read_dir(cache)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|extension| extension.to_str()) == Some("md")
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("stdin-"))
        })
        .collect::<Vec<_>>();
    pages.sort_by_key(|path| {
        std::cmp::Reverse(
            std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok(),
        )
    });
    let (protected, unprotected): (Vec<_>, Vec<_>) = pages
        .into_iter()
        .partition(|page| page.with_extension("replies.json").exists());
    let allowed = keep.saturating_sub(protected.len());
    for page in unprotected.into_iter().skip(allowed) {
        if page == preserve {
            continue;
        }
        std::fs::remove_file(&page)?;
    }
    Ok(())
}

fn unique_suffix() -> Result<String, Box<dyn Error>> {
    Ok(format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ))
}

fn scheme_flag(scheme: Scheme) -> &'static str {
    match scheme {
        Scheme::Dark => "--dark",
        Scheme::Light => "--light",
    }
}

fn cache_dir() -> Result<PathBuf, Box<dyn Error>> {
    paths()
        .cache_dir()
        .ok_or_else(|| "a cache directory is required".into())
}

fn launch_viewer(
    viewer: Viewer,
    socket: &Path,
    scheme: Scheme,
) -> Result<Option<std::process::Child>, Box<dyn Error>> {
    if ipc::connect(socket).is_ok() {
        return Ok(None);
    }
    let child = viewer_command(viewer)?
        .arg(scheme_flag(scheme))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| launch_error(viewer, &error))?;
    Ok(Some(child))
}

fn launch_error(viewer: Viewer, error: &std::io::Error) -> String {
    if error.kind() != std::io::ErrorKind::NotFound {
        return format!("could not start {}: {error}", viewer.program());
    }
    match viewer {
        Viewer::View => "limpid-view is not installed; run install.sh".into(),
        Viewer::Host => "limpid-host is not installed; it is built only with \
                         LIMPID_WEBKIT=1 ./install.sh, and Markdown opens in limpid-view without it"
            .into(),
    }
}

fn viewer_command(viewer: Viewer) -> Result<Command, Box<dyn Error>> {
    let sibling = std::env::current_exe()?.with_file_name(viewer.program());
    let executable = if sibling.exists() {
        sibling
    } else {
        PathBuf::from(viewer.program())
    };
    Ok(detached_command(executable))
}

/// The viewer outlives the caller, so it must not share the caller's process
/// group: Ctrl-Z or Ctrl-C aimed at the launching shell or agent would
/// otherwise stop or kill every open window along with it.
fn detached_command(program: impl AsRef<OsStr>) -> Command {
    limpid_platform::detached(program)
}

fn wait_socket(
    viewer: Viewer,
    socket: &Path,
    child: &mut Option<std::process::Child>,
) -> Result<(), Box<dyn Error>> {
    for _ in 0..200 {
        if ipc::connect(socket).is_ok() {
            return Ok(());
        }
        if let Some(child) = child
            && let Some(status) = child.try_wait()?
        {
            return Err(format!(
                "{} exited before opening its socket: {status}",
                viewer.program()
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(format!(
        "{} did not open its socket within two seconds",
        viewer.program()
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Through `ps`, which Linux and macOS both have; there is no /proc on macOS.
    fn process_group_of(pid: u32) -> u32 {
        let output = Command::new("ps")
            .args(["-o", "pgid=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        String::from_utf8(output.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    #[test]
    fn should_lead_its_own_process_group_when_spawned_detached() {
        let mut child = detached_command("sleep").arg("5").spawn().unwrap();
        let child_group = process_group_of(child.id());
        let own_group = process_group_of(std::process::id());
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(child_group, child.id());
        assert_ne!(child_group, own_group);
    }

    fn html(path: &str, sidecar: Option<&str>) -> Target {
        Target::Html {
            path: path.into(),
            sidecar: sidecar.map(Into::into),
        }
    }

    #[test]
    fn should_send_markdown_stdin_and_agent_pages_to_the_view_when_nothing_is_forced() {
        for target in [
            Target::Markdown("notes.md".into()),
            Target::Stdin,
            html("claude-1.html", Some("claude-1.md")),
        ] {
            assert_eq!(choose_viewer(&target, None), Ok(Viewer::View), "{target:?}");
        }
    }

    #[test]
    fn should_send_plain_html_to_the_host_when_nothing_is_forced() {
        assert_eq!(
            choose_viewer(&html("page.html", None), None),
            Ok(Viewer::Host)
        );
    }

    #[test]
    fn should_honour_a_forced_host_for_every_target() {
        for target in [
            Target::Markdown("notes.md".into()),
            Target::Stdin,
            html("claude-1.html", Some("claude-1.md")),
            html("page.html", None),
        ] {
            assert_eq!(
                choose_viewer(&target, Some(Viewer::Host)),
                Ok(Viewer::Host),
                "{target:?}"
            );
        }
    }

    #[test]
    fn should_refuse_a_forced_view_when_html_has_no_markdown_beside_it() {
        let error = choose_viewer(&html("page.html", None), Some(Viewer::View)).unwrap_err();
        assert!(error.contains("no Markdown"), "{error}");
        assert_eq!(
            choose_viewer(&html("a.html", Some("a.md")), Some(Viewer::View)),
            Ok(Viewer::View)
        );
    }

    #[test]
    fn should_parse_viewer_names_and_reject_others() {
        assert_eq!(Viewer::parse("view"), Ok(Viewer::View));
        assert_eq!(Viewer::parse("native"), Ok(Viewer::View));
        assert_eq!(Viewer::parse("host"), Ok(Viewer::Host));
        assert_eq!(Viewer::parse("webkit"), Ok(Viewer::Host));
        assert!(Viewer::parse("").is_err());
        assert!(Viewer::parse("View").is_err());
    }

    #[test]
    fn should_keep_view_and_host_sockets_apart_when_both_run_in_one_runtime_directory() {
        let runtime = Path::new("/run/user/1000");
        assert_eq!(
            Viewer::View.socket(runtime, Scheme::Light),
            PathBuf::from("/run/user/1000/limpid-view-light.sock")
        );
        assert_eq!(
            Viewer::Host.socket(runtime, Scheme::Light),
            PathBuf::from("/run/user/1000/limpid-light.sock")
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("limpid-route-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn should_find_the_sidecar_when_markdown_and_meta_sit_beside_the_page() {
        let dir = scratch("sidecar");
        let page = dir.join("codex-1.html");
        std::fs::write(&page, "<html>").unwrap();
        std::fs::write(dir.join("codex-1.md"), "# Hi").unwrap();
        std::fs::write(dir.join("codex-1.meta.json"), "{}").unwrap();
        assert_eq!(agent_sidecar(&page), Some(dir.join("codex-1.md")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_not_treat_an_exported_page_as_an_agent_page_when_it_has_no_meta_file() {
        let dir = scratch("export");
        let page = dir.join("notes.html");
        std::fs::write(&page, "<html>").unwrap();
        std::fs::write(dir.join("notes.md"), "# Notes").unwrap();
        assert_eq!(agent_sidecar(&page), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_not_find_a_sidecar_when_only_the_meta_file_exists() {
        let dir = scratch("meta-only");
        let page = dir.join("pi-1.html");
        std::fs::write(&page, "<html>").unwrap();
        std::fs::write(dir.join("pi-1.meta.json"), "{}").unwrap();
        assert_eq!(agent_sidecar(&page), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_list_every_target_as_an_absolute_path_in_order() {
        let cwd = std::env::current_dir().unwrap();
        let args = argument_list(
            std::ffi::OsStr::new("a.md"),
            &["sub/b.md".into(), "/abs/c.md".into()],
        )
        .unwrap();
        assert_eq!(
            args,
            vec![
                cwd.join("a.md"),
                cwd.join("sub/b.md"),
                PathBuf::from("/abs/c.md")
            ]
        );
    }

    #[test]
    fn should_refuse_standard_input_among_several_targets() {
        let error = argument_list(std::ffi::OsStr::new("a.md"), &["-".into()]).unwrap_err();
        assert!(error.contains("standard input"), "{error}");
        assert!(argument_list(std::ffi::OsStr::new("-"), &["b.md".into()]).is_err());
    }

    #[test]
    fn should_classify_targets_by_extension_and_dash() {
        assert_eq!(Target::classify(Path::new("-")), Target::Stdin);
        assert_eq!(
            Target::classify(Path::new("notes.md")),
            Target::Markdown("notes.md".into())
        );
        assert_eq!(
            Target::classify(Path::new("README")),
            Target::Markdown("README".into()),
            "anything that is not HTML is read as Markdown"
        );
        assert_eq!(
            Target::classify(Path::new("/nonexistent/p.html")),
            Target::Html {
                path: "/nonexistent/p.html".into(),
                sidecar: None
            }
        );
    }

    #[test]
    fn should_say_how_to_get_the_host_when_it_is_not_installed() {
        let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
        let message = launch_error(Viewer::Host, &missing);
        assert!(message.contains("LIMPID_WEBKIT=1"), "{message}");
        let other = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(launch_error(Viewer::View, &other).contains("limpid-view"));
    }

    #[test]
    fn should_treat_htm_like_html_when_classifying() {
        for name in [
            "/nonexistent/p.htm",
            "/nonexistent/P.HTM",
            "/nonexistent/p.Html",
        ] {
            assert!(
                matches!(Target::classify(Path::new(name)), Target::Html { .. }),
                "{name}"
            );
        }
        assert!(matches!(
            Target::classify(Path::new("notes.htmx")),
            Target::Markdown(_)
        ));
        assert_eq!(
            choose_viewer(&Target::classify(Path::new("/nonexistent/p.htm")), None),
            Ok(Viewer::Host)
        );
    }

    #[test]
    fn should_find_the_sidecar_when_an_agent_page_is_named_htm() {
        let dir = scratch("htm-sidecar");
        let page = dir.join("claude-1.htm");
        std::fs::write(&page, "<html>").unwrap();
        std::fs::write(dir.join("claude-1.md"), "# x").unwrap();
        std::fs::write(dir.join("claude-1.meta.json"), "{}").unwrap();
        assert_eq!(
            Target::classify(&page),
            Target::Html {
                path: page,
                sidecar: Some(dir.join("claude-1.md"))
            }
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_name_the_variable_when_the_environment_viewer_is_unknown() {
        let error = forced_from_environment(Some("bogus")).unwrap_err();
        assert!(error.contains("LIMPID_VIEWER"), "{error}");
        assert!(error.contains("bogus"), "{error}");
    }

    #[test]
    fn should_force_nothing_when_the_environment_viewer_is_unset_or_empty() {
        assert_eq!(forced_from_environment(None), Ok(None));
        assert_eq!(forced_from_environment(Some("")), Ok(None));
        assert_eq!(
            forced_from_environment(Some("host")),
            Ok(Some(Viewer::Host))
        );
    }

    fn stdin_page(dir: &Path, name: &str, age_seconds: u64) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, "x").unwrap();
        let modified = std::time::SystemTime::now() - Duration::from_secs(age_seconds);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        path
    }

    #[test]
    fn should_keep_only_the_newest_stdin_pages_when_pruning() {
        let dir = scratch("prune-newest");
        let pages: Vec<PathBuf> = (0..8)
            .map(|age| stdin_page(&dir, &format!("stdin-{age}.md"), age * 10 + 10))
            .collect();
        prune_stdin_pages(&dir, &pages[0], 3).unwrap();
        let kept: Vec<bool> = pages.iter().map(|page| page.exists()).collect();
        assert_eq!(kept, [true, true, true, false, false, false, false, false]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_never_touch_other_files_when_pruning_stdin_pages() {
        let dir = scratch("prune-others");
        let other_files = [
            stdin_page(&dir, "notes.md", 1000),
            stdin_page(&dir, "claude-1.md", 1000),
            stdin_page(&dir, "stdin-note.html", 1000),
            stdin_page(&dir, "page-1.html", 1000),
        ];
        let newest = stdin_page(&dir, "stdin-new.md", 1);
        prune_stdin_pages(&dir, &newest, 1).unwrap();
        for file in other_files {
            assert!(file.exists(), "{}", file.display());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_keep_the_page_just_written_when_its_mtime_is_old() {
        let dir = scratch("prune-preserve");
        let fresh = stdin_page(&dir, "stdin-fresh.md", 99_999);
        stdin_page(&dir, "stdin-a.md", 10);
        stdin_page(&dir, "stdin-b.md", 20);
        prune_stdin_pages(&dir, &fresh, 1).unwrap();
        assert!(fresh.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_keep_a_stdin_page_with_replies_when_pruning() {
        let dir = scratch("prune-replies");
        let answered = stdin_page(&dir, "stdin-answered.md", 5000);
        std::fs::write(dir.join("stdin-answered.replies.json"), "{}").unwrap();
        let newest = stdin_page(&dir, "stdin-new.md", 1);
        let middle = stdin_page(&dir, "stdin-mid.md", 100);
        prune_stdin_pages(&dir, &newest, 2).unwrap();
        assert!(answered.exists(), "replies are the user's work");
        assert!(newest.exists());
        assert!(!middle.exists(), "the protected page uses one of the slots");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn should_take_the_first_nonempty_line_when_reading_the_picker_result() {
        assert_eq!(picked_path(b""), None);
        assert_eq!(picked_path(b"\n  \n"), None);
        assert_eq!(
            picked_path(b"/tmp/a.md\n/tmp/b.md\n"),
            Some(PathBuf::from("/tmp/a.md"))
        );
        assert_eq!(
            picked_path(b"/tmp/a.md\r\n"),
            Some(PathBuf::from("/tmp/a.md"))
        );
    }

    #[test]
    fn should_fail_without_panicking_when_the_cache_is_missing_while_pruning() {
        let missing = std::env::temp_dir().join("limpid-route-no-such-cache");
        assert!(prune_stdin_pages(&missing, &missing.join("stdin-x.md"), 3).is_err());
    }
}
