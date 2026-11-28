//! The `:` command line: parsing, and the small text editor behind both the
//! `:` and `/` prompts.

use crate::{
    paint::{Canvas, Rect},
    text::{Fonts, TextBlock, TextStyle},
    theme::{Color, Theme},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickScope {
    All,
    Recent,
}

/// What a command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `:q`, refused while there are unsaved changes.
    Quit,
    /// `:q!`
    QuitForce,
    /// `:w`
    Write,
    /// `:wq` and `:x`; `force` for `:wq!` and `:x!`.
    WriteQuit {
        force: bool,
    },
    /// Save and export feedback, keeping the window open.
    Export,
    /// `:!cmd`, run by the user's shell.
    Shell(String),
    Open,
    Recent,
    /// A command about the window's buffers, handled by the window.
    Buffer(BufferCommand),
    /// An empty line.
    Empty,
    Unknown(String),
}

/// A buffer named by a buffer command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BufferTarget {
    /// `:b 3`
    Number(usize),
    /// `:b notes`: a unique substring of a title or path.
    Name(String),
    /// `:b#`
    Alternate,
    /// `:bn`
    Next,
    /// `:bp`
    Previous,
    /// `:bfirst`
    First,
    /// `:blast`
    Last,
}

/// Which list the overlay shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    /// `:ls`
    Buffers,
    /// `:jumps`
    Jumps,
    /// `:args`
    Args,
    /// `gf` found several files.
    Files,
}

/// A move through the argument list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgMove {
    /// `:next`, `:n`
    Next,
    /// `:prev`, `:N`
    Previous,
    /// `:first`
    First,
    /// `:last`
    Last,
}

/// What the window does for a buffer command. The page only passes these up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BufferCommand {
    /// `:e PATH`; `:e #` is [`BufferTarget::Alternate`] through `Go`.
    Edit(String),
    Go(BufferTarget),
    /// `:bd [N]`, `:bd! [N]`: `None` is the current buffer.
    Delete {
        target: Option<BufferTarget>,
        force: bool,
    },
    /// `:ls`, `:jumps`
    List(ListKind),
    /// `ctrl+o` (negative) and `ctrl+i`: steps through the jumplist.
    Jump(i64),
    /// `:clearjumps`
    ClearJumps,
    /// `:next`, `:prev`, `:first`, `:last`.
    Arg(ArgMove),
    /// `:argadd PATH`
    ArgAdd(String),
    /// `:argdelete PATH`
    ArgDelete(String),
    /// `:q` once the current page has nothing unsaved; `:q!` with `force`.
    /// Refused while a hidden buffer has unsaved changes, unless `force`.
    /// `write` is `:wq`: the current page is saved as it closes instead of
    /// refusing, and `force` spares it.
    Quit {
        force: bool,
        write: bool,
    },
    /// `:qa`, `:qa!`: `:q` for every window.
    QuitAll {
        force: bool,
    },
    /// `:wa`: save every modified buffer in every window.
    WriteAll,
    /// `:wqa`, `:xa`: `:wa`, then `:qa`.
    WriteQuitAll,
    /// `:cd [DIR]`: change the window's working directory. `None` is home,
    /// `-` the directory before; a relative path starts from the current one.
    Cd(Option<String>),
    /// `:pwd`
    Pwd,
}

/// `:b`'s argument: `#`, a number, or a name.
fn buffer_target(argument: &str) -> BufferTarget {
    if argument == "#" {
        return BufferTarget::Alternate;
    }
    match argument.parse::<usize>() {
        Ok(number) => BufferTarget::Number(number),
        Err(_) => BufferTarget::Name(argument.to_owned()),
    }
}

/// Split `name` into the command word (with a trailing `!` kept) and the rest.
/// `b#` and `b3` have no space, as in vim.
fn split_command(name: &str) -> (&str, &str) {
    let word_end = name
        .char_indices()
        .find(|(_, character)| !character.is_ascii_alphabetic())
        .map_or(name.len(), |(at, _)| at);
    let word_end = if name[word_end..].starts_with('!') {
        word_end + 1
    } else {
        word_end
    };
    (&name[..word_end], name[word_end..].trim())
}

/// The buffer commands, which take arguments.
fn parse_buffer_command(name: &str) -> Option<Command> {
    let (word, argument) = split_command(name);
    let go = |target| Some(Command::Buffer(BufferCommand::Go(target)));
    let no_argument = argument.is_empty();
    match word {
        "e" | "edit" if argument == "#" => go(BufferTarget::Alternate),
        "e" | "edit" if !no_argument => {
            Some(Command::Buffer(BufferCommand::Edit(argument.to_owned())))
        }
        "b" | "buffer" if !no_argument => go(buffer_target(argument)),
        "bn" | "bnext" if no_argument => go(BufferTarget::Next),
        "bp" | "bprevious" | "bN" | "bNext" if no_argument => go(BufferTarget::Previous),
        "bf" | "bfirst" | "br" | "brewind" if no_argument => go(BufferTarget::First),
        "bl" | "blast" if no_argument => go(BufferTarget::Last),
        "bd" | "bdelete" | "bd!" | "bdelete!" => Some(Command::Buffer(BufferCommand::Delete {
            target: (!no_argument).then(|| buffer_target(argument)),
            force: word.ends_with('!'),
        })),
        "ls" | "buffers" | "files" if no_argument => {
            Some(Command::Buffer(BufferCommand::List(ListKind::Buffers)))
        }
        "ju" | "jumps" if no_argument => {
            Some(Command::Buffer(BufferCommand::List(ListKind::Jumps)))
        }
        "cle" | "clearjumps" if no_argument => Some(Command::Buffer(BufferCommand::ClearJumps)),
        "ar" | "args" if no_argument => Some(Command::Buffer(BufferCommand::List(ListKind::Args))),
        "n" | "next" if no_argument => Some(Command::Buffer(BufferCommand::Arg(ArgMove::Next))),
        "N" | "Next" | "prev" | "previous" if no_argument => {
            Some(Command::Buffer(BufferCommand::Arg(ArgMove::Previous)))
        }
        "fir" | "first" | "rew" | "rewind" if no_argument => {
            Some(Command::Buffer(BufferCommand::Arg(ArgMove::First)))
        }
        "la" | "last" if no_argument => Some(Command::Buffer(BufferCommand::Arg(ArgMove::Last))),
        "arga" | "argadd" if !no_argument => {
            Some(Command::Buffer(BufferCommand::ArgAdd(argument.to_owned())))
        }
        "argd" | "argdelete" if !no_argument => Some(Command::Buffer(BufferCommand::ArgDelete(
            argument.to_owned(),
        ))),
        "qa" | "qall" | "quita" | "quitall" if no_argument => {
            Some(Command::Buffer(BufferCommand::QuitAll { force: false }))
        }
        "qa!" | "qall!" | "quita!" | "quitall!" if no_argument => {
            Some(Command::Buffer(BufferCommand::QuitAll { force: true }))
        }
        "wa" | "wall" if no_argument => Some(Command::Buffer(BufferCommand::WriteAll)),
        "cd" | "chd" | "chdir" | "lcd" | "lch" | "lchdir" => Some(Command::Buffer(
            BufferCommand::Cd((!no_argument).then(|| argument.to_owned())),
        )),
        "pw" | "pwd" if no_argument => Some(Command::Buffer(BufferCommand::Pwd)),
        "wqa" | "wqall" | "xa" | "xall" if no_argument => {
            Some(Command::Buffer(BufferCommand::WriteQuitAll))
        }
        _ => None,
    }
}

/// Parse a command line. Leading colons and surrounding space are ignored.
pub fn parse(line: &str) -> Command {
    let name = line.trim().trim_start_matches(':').trim();
    if let Some(command) = name.strip_prefix('!') {
        return Command::Shell(command.trim().to_owned());
    }
    if let Some(command) = parse_buffer_command(name) {
        return command;
    }
    match name {
        "" => Command::Empty,
        "q" | "quit" => Command::Quit,
        "q!" | "quit!" => Command::QuitForce,
        "w" | "write" => Command::Write,
        "export" => Command::Export,
        "open" => Command::Open,
        "recent" => Command::Recent,
        "wq" | "x" | "xit" | "exit" => Command::WriteQuit { force: false },
        "wq!" | "x!" | "xit!" | "exit!" => Command::WriteQuit { force: true },
        other => Command::Unknown(other.to_owned()),
    }
}

/// What the prompt shows while it is empty.
pub const COMMAND_PLACEHOLDER: &str =
    "q    w    wq    wa    e    ls    b N    b#    bd    open    recent    cd    q!    qa    !cmd";

/// The text being typed on a prompt line. Edits happen at the end of the line
/// only, as in a shell without cursor keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineEditor {
    text: String,
}

impl LineEditor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn clear(&mut self) {
        self.text.clear();
    }

    /// Append typed characters. Control characters and newlines are dropped.
    pub fn insert(&mut self, typed: &str) {
        self.text
            .extend(typed.chars().filter(|character| !character.is_control()));
    }

    /// Append pasted text. A prompt is one line, so line breaks are folded:
    /// a trailing `\` continues onto the next line, blank lines go, and for a
    /// shell command (`shell`) whole-line `#` comments go and the remaining
    /// lines are joined with `; ` as the shell would run them. Elsewhere lines
    /// are joined with a space.
    pub fn paste(&mut self, pasted: &str, shell: bool) {
        self.insert(&fold_lines(pasted, shell));
    }

    /// Remove the last character. Returns false when the line was empty, which
    /// is how Backspace on an empty prompt closes it.
    pub fn backspace(&mut self) -> bool {
        self.text.pop().is_some()
    }

    /// Remove the last word and the space before it (Ctrl-w).
    pub fn delete_word(&mut self) {
        let trimmed = self.text.trim_end().len();
        self.text.truncate(trimmed);
        let keep = self.text.rfind(char::is_whitespace).map_or(0, |at| at + 1);
        self.text.truncate(keep);
    }
}

/// One line for `text`; see [`LineEditor::paste`].
pub fn fold_lines(text: &str, shell: bool) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut continued = String::new();
    for raw in text.lines() {
        let line = raw.replace('\t', " ");
        let line = line.trim_end();
        let line = if continued.is_empty() {
            line
        } else {
            line.trim_start()
        };
        if let Some(head) = line.strip_suffix('\\') {
            continued.push_str(head.trim_end());
            continued.push(' ');
            continue;
        }
        continued.push_str(line);
        let whole = std::mem::take(&mut continued);
        let whole = whole.trim();
        if whole.is_empty() || (shell && whole.starts_with('#')) {
            continue;
        }
        lines.push(whole.to_owned());
    }
    let tail = continued.trim();
    if !tail.is_empty() && !(shell && tail.starts_with('#')) {
        lines.push(tail.to_owned());
    }
    lines.join(if shell { "; " } else { " " })
}

/// The shell command a fenced code block holds, when its language is a shell
/// (or it has none). `console` blocks keep only their `$ ` lines.
pub fn shell_block(markdown: &str) -> Option<String> {
    let opening = markdown.lines().next()?.trim_start();
    let info = opening.trim_start_matches(['`', '~']).trim();
    let lang = info
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let body = super::yank::fence_body(markdown)?;
    let body = match lang.as_str() {
        "" | "bash" | "sh" | "shell" | "zsh" | "fish" => body,
        "console" | "shell-session" | "shellsession" | "terminal" => body
            .lines()
            .filter_map(|line| {
                let line = line.trim_start();
                line.strip_prefix("$ ")
                    .or_else(|| line.strip_prefix("% "))
                    .or_else(|| (line == "$").then_some(""))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    let command = fold_lines(&body, true);
    (!command.is_empty()).then_some(command)
}

/// The `:` bar along the bottom, above the bottom `reserved` pixels that
/// belong to the status bar: a teal `:` already typed, then the line, on the
/// surface colour inside a teal border.
pub fn paint_bar(
    canvas: &mut Canvas,
    fonts: &mut Fonts,
    theme: &Theme,
    scale: f32,
    reserved: f32,
    text: &str,
) {
    let (width, total) = (canvas.width() as f32, canvas.height() as f32 - reserved);
    let size = (14.0 * scale).round().max(8.0);
    let (inset, pad_x, pad_y) = (22.0 * scale, 12.0 * scale, 8.0 * scale);
    let bar_height = size * 1.4 + 2.0 * pad_y;
    let bar_width = width - 2.0 * inset;
    if bar_width < 4.0 * pad_x || total < bar_height + 18.0 * scale {
        return;
    }
    let rect = Rect::new(
        inset,
        total - 18.0 * scale - bar_height,
        bar_width,
        bar_height,
    );
    let radius = 7.0 * scale;
    canvas.fill_rounded_rect(rect, radius, theme.surface);
    canvas.stroke_rounded_rect(rect, radius, scale.round().max(1.0), theme.teal);
    let shape = |fonts: &mut Fonts, text: &str, color: Color| {
        let mut block = TextBlock::new(fonts, size, size * 1.4);
        block.set_text(fonts, text, TextStyle::mono(color), &theme.families);
        block.set_width(fonts, None);
        block
    };
    let text_y = rect.y + pad_y;
    let sigil = shape(fonts, ":", theme.teal);
    canvas.draw_text(fonts, &sigil, rect.x + pad_x, text_y, theme.teal);
    let x = rect.x + pad_x + extent(&sigil) + 4.0 * scale;
    let caret_x = if text.is_empty() {
        let hint = shape(fonts, COMMAND_PLACEHOLDER, theme.faint);
        canvas.draw_text(fonts, &hint, x, text_y, theme.faint);
        x
    } else {
        let line = shape(fonts, text, theme.ink);
        canvas.draw_text(fonts, &line, x, text_y, theme.ink);
        x + extent(&line) + scale
    };
    let caret_x = caret_x.min(rect.right() - pad_x);
    canvas.fill_rect(
        Rect::new(caret_x, text_y + size * 0.15, 2.0 * scale, size * 1.1),
        theme.teal,
    );
}

fn extent(block: &TextBlock) -> f32 {
    block
        .glyphs()
        .map(|glyph| glyph.x + glyph.width)
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_parse_cd_with_and_without_a_directory() {
        let cd = |argument: Option<&str>| {
            Command::Buffer(BufferCommand::Cd(argument.map(str::to_owned)))
        };
        assert_eq!(parse("cd"), cd(None));
        assert_eq!(parse("cd ~/Projects/limpid"), cd(Some("~/Projects/limpid")));
        assert_eq!(parse("cd -"), cd(Some("-")));
        assert_eq!(parse("cd .."), cd(Some("..")));
        assert_eq!(
            parse("cd.."),
            cd(Some("..")),
            "vim needs no space before .."
        );
        assert_eq!(
            parse("cd  2026-11-25 - Sprint Master Plan  "),
            cd(Some("2026-11-25 - Sprint Master Plan")),
            "spaces inside a name stay"
        );
        assert_eq!(parse("chdir /tmp"), cd(Some("/tmp")));
        assert_eq!(parse("lcd /tmp"), cd(Some("/tmp")));
        assert_eq!(parse("pwd"), Command::Buffer(BufferCommand::Pwd));
        assert_eq!(parse("pw"), Command::Buffer(BufferCommand::Pwd));
        assert_eq!(parse("pwd x"), Command::Unknown("pwd x".into()));
        assert_eq!(parse("cdx"), Command::Unknown("cdx".into()));
    }

    #[test]
    fn should_parse_the_known_commands_when_the_line_is_exact() {
        assert_eq!(parse("q"), Command::Quit);
        assert_eq!(parse("q!"), Command::QuitForce);
        assert_eq!(parse("w"), Command::Write);
        assert_eq!(parse("wq"), Command::WriteQuit { force: false });
        assert_eq!(parse("x"), Command::WriteQuit { force: false });
        assert_eq!(parse("export"), Command::Export);
        assert_eq!(parse("open"), Command::Open);
        assert_eq!(parse("recent"), Command::Recent);
    }

    #[test]
    fn should_ignore_colons_and_space_when_parsing() {
        assert_eq!(parse(":q"), Command::Quit);
        assert_eq!(parse("  ::wq  "), Command::WriteQuit { force: false });
        assert_eq!(parse(": q!"), Command::QuitForce);
    }

    #[test]
    fn should_report_empty_and_unknown_lines_when_nothing_matches() {
        assert_eq!(parse(""), Command::Empty);
        assert_eq!(parse(" : "), Command::Empty);
        assert_eq!(parse("frobnicate"), Command::Unknown("frobnicate".into()));
        assert_eq!(parse("Q"), Command::Unknown("Q".into()));
        assert_eq!(parse("q !"), Command::Unknown("q !".into()));
        assert_eq!(parse("wq !"), Command::Unknown("wq !".into()));
        assert_eq!(parse("qa 2"), Command::Unknown("qa 2".into()));
    }

    #[test]
    fn should_parse_a_shell_command_when_the_line_starts_with_a_bang() {
        assert_eq!(parse("!ls -la"), Command::Shell("ls -la".into()));
        assert_eq!(parse(":!ls"), Command::Shell("ls".into()));
        assert_eq!(
            parse("  :! git status  "),
            Command::Shell("git status".into())
        );
        assert_eq!(parse("!"), Command::Shell("".into()));
        assert_eq!(parse(":q!"), Command::QuitForce);
    }

    #[test]
    fn should_survive_odd_input_when_parsing() {
        assert_eq!(parse("\u{0}"), Command::Unknown("\u{0}".into()));
        assert!(matches!(parse(&"q".repeat(10_000)), Command::Unknown(_)));
        assert_eq!(
            parse("\u{3053}\u{3093}"),
            Command::Unknown("\u{3053}\u{3093}".into())
        );
    }

    fn go(target: BufferTarget) -> Command {
        Command::Buffer(BufferCommand::Go(target))
    }

    #[test]
    fn should_parse_buffer_switches_when_given_a_number_name_or_hash() {
        assert_eq!(parse("b 3"), go(BufferTarget::Number(3)));
        assert_eq!(parse("b3"), go(BufferTarget::Number(3)));
        assert_eq!(parse("buffer 12"), go(BufferTarget::Number(12)));
        assert_eq!(parse("b notes"), go(BufferTarget::Name("notes".into())));
        assert_eq!(parse("b#"), go(BufferTarget::Alternate));
        assert_eq!(parse("b #"), go(BufferTarget::Alternate));
        assert_eq!(parse("e #"), go(BufferTarget::Alternate));
        assert_eq!(parse("e#"), go(BufferTarget::Alternate));
    }

    #[test]
    fn should_parse_buffer_motions_when_they_have_no_argument() {
        assert_eq!(parse("bn"), go(BufferTarget::Next));
        assert_eq!(parse("bnext"), go(BufferTarget::Next));
        assert_eq!(parse("bp"), go(BufferTarget::Previous));
        assert_eq!(parse("bN"), go(BufferTarget::Previous));
        assert_eq!(parse("bfirst"), go(BufferTarget::First));
        assert_eq!(parse("brewind"), go(BufferTarget::First));
        assert_eq!(parse("blast"), go(BufferTarget::Last));
        assert_eq!(parse("bn 2"), Command::Unknown("bn 2".into()));
        assert_eq!(parse("b"), Command::Unknown("b".into()));
    }

    #[test]
    fn should_parse_edit_with_the_path_kept_whole_when_it_has_spaces() {
        assert_eq!(
            parse("e ~/my notes/a.md"),
            Command::Buffer(BufferCommand::Edit("~/my notes/a.md".into()))
        );
        assert_eq!(
            parse("edit ./x.md"),
            Command::Buffer(BufferCommand::Edit("./x.md".into()))
        );
        assert_eq!(parse("e"), Command::Unknown("e".into()));
    }

    #[test]
    fn should_parse_buffer_delete_with_and_without_a_bang_or_number() {
        let delete = |target, force| Command::Buffer(BufferCommand::Delete { target, force });
        assert_eq!(parse("bd"), delete(None, false));
        assert_eq!(parse("bd!"), delete(None, true));
        assert_eq!(parse("bd 2"), delete(Some(BufferTarget::Number(2)), false));
        assert_eq!(parse("bd! 2"), delete(Some(BufferTarget::Number(2)), true));
        assert_eq!(
            parse("bdelete2"),
            delete(Some(BufferTarget::Number(2)), false)
        );
    }

    #[test]
    fn should_parse_the_window_wide_quit_and_write_commands() {
        let buffer = Command::Buffer;
        assert_eq!(parse("qa"), buffer(BufferCommand::QuitAll { force: false }));
        assert_eq!(
            parse("qall"),
            buffer(BufferCommand::QuitAll { force: false })
        );
        assert_eq!(parse("qa!"), buffer(BufferCommand::QuitAll { force: true }));
        assert_eq!(parse("wa"), buffer(BufferCommand::WriteAll));
        assert_eq!(parse("wall"), buffer(BufferCommand::WriteAll));
        assert_eq!(parse("wqa"), buffer(BufferCommand::WriteQuitAll));
        assert_eq!(parse("xa"), buffer(BufferCommand::WriteQuitAll));
        assert_eq!(parse("wq!"), Command::WriteQuit { force: true });
        assert_eq!(parse("x!"), Command::WriteQuit { force: true });
    }

    #[test]
    fn should_parse_the_argument_list_commands() {
        let buffer = Command::Buffer;
        let arg = |motion| Command::Buffer(BufferCommand::Arg(motion));
        assert_eq!(parse("args"), buffer(BufferCommand::List(ListKind::Args)));
        assert_eq!(parse("n"), arg(ArgMove::Next));
        assert_eq!(parse("next"), arg(ArgMove::Next));
        assert_eq!(parse("N"), arg(ArgMove::Previous));
        assert_eq!(parse("prev"), arg(ArgMove::Previous));
        assert_eq!(parse("previous"), arg(ArgMove::Previous));
        assert_eq!(parse("first"), arg(ArgMove::First));
        assert_eq!(parse("rewind"), arg(ArgMove::First));
        assert_eq!(parse("last"), arg(ArgMove::Last));
        assert_eq!(
            parse("argadd notes/b.md"),
            buffer(BufferCommand::ArgAdd("notes/b.md".into()))
        );
        assert_eq!(
            parse("argd b.md"),
            buffer(BufferCommand::ArgDelete("b.md".into()))
        );
        assert_eq!(parse("argadd"), Command::Unknown("argadd".into()));
        assert_eq!(parse("n 2"), Command::Unknown("n 2".into()));
    }

    #[test]
    fn should_parse_the_jumplist_commands() {
        let buffer = Command::Buffer;
        assert_eq!(parse("jumps"), buffer(BufferCommand::List(ListKind::Jumps)));
        assert_eq!(parse("ju"), buffer(BufferCommand::List(ListKind::Jumps)));
        assert_eq!(parse("clearjumps"), buffer(BufferCommand::ClearJumps));
        assert_eq!(parse("cle"), buffer(BufferCommand::ClearJumps));
    }

    #[test]
    fn should_parse_every_name_of_the_buffer_list() {
        let list = Command::Buffer(BufferCommand::List(ListKind::Buffers));
        assert_eq!(parse("ls"), list);
        assert_eq!(parse("buffers"), list);
        assert_eq!(parse("files"), list);
    }

    #[test]
    fn should_append_and_delete_when_editing_a_line() {
        let mut line = LineEditor::default();
        assert!(!line.backspace(), "nothing to delete");
        line.insert("wq");
        assert_eq!(line.text(), "wq");
        assert!(line.backspace());
        assert_eq!(line.text(), "w");
        line.clear();
        assert!(line.is_empty());
    }

    #[test]
    fn should_drop_control_characters_when_inserting() {
        let mut line = LineEditor::default();
        line.insert("a\nb\tc\u{1b}d");
        assert_eq!(line.text(), "abcd");
    }

    #[test]
    fn should_delete_a_word_at_a_time_when_pressing_ctrl_w() {
        let mut line = LineEditor::default();
        line.insert("foo bar  baz");
        line.delete_word();
        assert_eq!(line.text(), "foo bar  ");
        line.delete_word();
        assert_eq!(line.text(), "foo ");
        line.delete_word();
        assert_eq!(line.text(), "");
        line.delete_word();
        assert_eq!(line.text(), "");
    }

    #[test]
    fn should_delete_whole_characters_when_the_line_has_multibyte_text() {
        let mut line = LineEditor::default();
        line.insert("caf\u{e9}\u{4e16}");
        assert!(line.backspace());
        assert_eq!(line.text(), "caf\u{e9}");
    }

    #[test]
    fn should_insert_pasted_text_when_it_is_one_line() {
        let mut line = LineEditor::default();
        line.insert("!");
        line.paste("git status\n", true);
        assert_eq!(line.text(), "!git status");
    }

    #[test]
    fn should_join_lines_with_semicolons_when_pasting_a_shell_command() {
        assert_eq!(
            fold_lines("cd crates\ncargo test\n", true),
            "cd crates; cargo test"
        );
        assert_eq!(fold_lines("a\n\n\nb", true), "a; b");
        assert_eq!(fold_lines("a\r\nb\r\n", true), "a; b");
    }

    #[test]
    fn should_join_with_spaces_when_pasting_into_search() {
        assert_eq!(fold_lines("one\ntwo\n# three", false), "one two # three");
    }

    #[test]
    fn should_follow_backslash_continuations_when_pasting() {
        assert_eq!(
            fold_lines("cargo build \\\n    --release \\\n    -p view\nls", true),
            "cargo build --release -p view; ls"
        );
        assert_eq!(fold_lines("dangling \\", true), "dangling");
    }

    #[test]
    fn should_drop_comment_lines_when_pasting_a_shell_command() {
        assert_eq!(
            fold_lines("# build it\ncargo build\n  # done", true),
            "cargo build"
        );
    }

    #[test]
    fn should_paste_nothing_when_the_clipboard_is_only_whitespace() {
        let mut line = LineEditor::default();
        line.paste(" \n\t\n ", true);
        assert!(line.is_empty());
        line.paste("", false);
        assert!(line.is_empty());
    }

    #[test]
    fn should_strip_control_characters_when_pasting() {
        let mut line = LineEditor::default();
        line.paste("echo \u{1b}[31mhi\u{7}", true);
        assert_eq!(line.text(), "echo [31mhi");
    }

    #[test]
    fn should_stage_shell_blocks_when_the_language_is_a_shell_or_missing() {
        assert_eq!(
            shell_block("```bash\nls -la\n```").as_deref(),
            Some("ls -la")
        );
        assert_eq!(shell_block("```sh\nmake\n```").as_deref(), Some("make"));
        assert_eq!(shell_block("```\nls\n```").as_deref(), Some("ls"));
        assert_eq!(shell_block("~~~zsh\nls\n~~~").as_deref(), Some("ls"));
        assert_eq!(
            shell_block("```Bash title=x\nls\n```").as_deref(),
            Some("ls")
        );
    }

    #[test]
    fn should_not_stage_a_block_when_it_is_another_language_or_not_code() {
        assert_eq!(shell_block("```rust\nfn main() {}\n```"), None);
        assert_eq!(shell_block("```python\nprint(1)\n```"), None);
        assert_eq!(shell_block("just a paragraph"), None);
        assert_eq!(shell_block("```bash\n\n```"), None);
        assert_eq!(shell_block(""), None);
    }

    #[test]
    fn should_keep_only_prompt_lines_when_the_block_is_a_console_session() {
        assert_eq!(
            shell_block("```console\n$ cargo test\nrunning 3 tests\n$ ls\nfile\n```").as_deref(),
            Some("cargo test; ls")
        );
    }

    #[test]
    fn should_fold_multi_line_blocks_when_staging_them() {
        assert_eq!(
            shell_block("```bash\n# go\ncd x \\\n  && make\necho ok\n```").as_deref(),
            Some("cd x && make; echo ok")
        );
    }

    #[test]
    fn should_paint_a_rounded_teal_bar_inset_from_the_edges_when_the_line_is_open() {
        let theme = Theme::dark();
        let mut fonts = Fonts::new();
        let (width, height, reserved) = (600usize, 300usize, 30.0);
        let mut pixels = vec![theme.bg.to_pixel(); width * height];
        let mut canvas = Canvas::new(&mut pixels, width as u32, height as u32);
        paint_bar(&mut canvas, &mut fonts, &theme, 1.0, reserved, "wq");
        let bottom = height - reserved as usize - 18 - 1;
        let teal = theme.teal.to_pixel();
        assert_eq!(pixels[bottom * width + width / 2], teal, "bottom border");
        assert_eq!(
            pixels[bottom * width + 21],
            theme.bg.to_pixel(),
            "22 px from the left edge"
        );
        assert_eq!(
            pixels[bottom * width + 22],
            theme.bg.to_pixel(),
            "the corner is rounded"
        );
        let below = (height - reserved as usize - 5) * width + width / 2;
        assert_eq!(
            pixels[below],
            theme.bg.to_pixel(),
            "nothing in the gap above the status bar"
        );
    }
}
