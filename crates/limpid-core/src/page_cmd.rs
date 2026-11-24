use limpid_core::{
    doc::{self, Block, BlockKind},
    replies,
    transport::{Handoff, Scheme},
};
use serde_json::{Value, json};
use std::{
    error::Error,
    io::Read,
    path::{Path, PathBuf},
};

const USAGE: &str = "usage: limpid-core page blocks|save|review|deliver PAGE";

pub fn run(args: &[std::ffi::OsString]) -> Result<(), Box<dyn Error>> {
    let (Some(op), Some(page), 2) = (
        args.first().and_then(|a| a.to_str()),
        args.get(1),
        args.len(),
    ) else {
        return Err(USAGE.into());
    };
    let page = Page::open(Path::new(page))?;
    match op {
        "blocks" => println!("{}", serde_json::to_string(&page.blocks()?)?),
        "save" => {
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input)?;
            let value: Value = serde_json::from_str(&input)?;
            let mut request = page.request;
            replies::save_pending(&mut request, &value)?;
        }
        "review" => println!("{}", replies::compose_review(&page.request, &page.title)?),
        "deliver" => {
            if !replies::has_feedback(&page.request)? {
                return Err("no feedback to deliver".into());
            }
            let message = replies::compose_review(&page.request, &page.title)?;
            replies::deliver_or_wake(&page.request, &message)?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

struct Page {
    request: Handoff,
    markdown: PathBuf,
    mode: doc::Mode,
    title: String,
}

impl Page {
    /// An agent page (`X.md` or `X.html` beside `X.meta.json`) or a Markdown file.
    fn open(path: &Path) -> Result<Self, Box<dyn Error>> {
        let meta_path = path.with_extension("meta.json");
        if meta_path.exists() {
            let meta: Value = serde_json::from_slice(&std::fs::read(&meta_path)?)?;
            let title = meta
                .get("title")
                .and_then(Value::as_str)
                .filter(|title| !title.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| stem(path));
            return Ok(Self {
                request: handoff(path.with_extension("html"), None),
                markdown: path.with_extension("md"),
                mode: doc::Mode::Agent,
                title,
            });
        }
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            return Err("page must be an agent page or a .md file".into());
        }
        let source = std::fs::canonicalize(path)?;
        let text = std::fs::read_to_string(&source)?;
        let request = handoff(source.clone(), Some((source.clone(), &text)));
        Ok(Self {
            request,
            markdown: source.clone(),
            mode: doc::Mode::File,
            title: stem(&source),
        })
    }

    fn blocks(&self) -> Result<Value, Box<dyn Error>> {
        let source = std::fs::read_to_string(&self.markdown)?;
        let settings = limpid_core::settings::Settings::load_default()?;
        let parsed = doc::parse(&source, self.mode, &settings);
        let mut out = Vec::new();
        flatten(&parsed.blocks, &source, 0, &mut out);
        Ok(json!({
            "markdown": self.markdown,
            "title": self.title,
            "source": source,
            "blocks": out,
        }))
    }
}

fn handoff(path: PathBuf, source: Option<(PathBuf, &str)>) -> Handoff {
    let (source, hash) = match source {
        Some((path, text)) => (Some(path), Some(replies::source_hash(text.as_bytes()))),
        None => (None, None),
    };
    Handoff {
        path,
        theme: Scheme::Dark,
        pane: None,
        source_backed: source.is_some(),
        source,
        source_hash: hash,
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Document".into())
}

fn line_of(source: &str, byte: usize) -> usize {
    source.as_bytes()[..byte.min(source.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

fn flatten(blocks: &[Block], source: &str, depth: usize, out: &mut Vec<Value>) {
    for block in blocks {
        let (kind, extra) = match &block.kind {
            BlockKind::Heading { level, id, .. } => ("heading", json!({"level": level, "id": id})),
            BlockKind::Paragraph(_) => ("paragraph", Value::Null),
            BlockKind::Code { lang, .. } => ("code", json!({"lang": lang})),
            BlockKind::Math { .. } => ("math", Value::Null),
            BlockKind::Mermaid { .. } => ("mermaid", Value::Null),
            BlockKind::List { .. } => ("list", Value::Null),
            BlockKind::Quote { .. } => ("quote", Value::Null),
            BlockKind::Table { .. } => ("table", Value::Null),
            BlockKind::Rule => ("rule", Value::Null),
            BlockKind::Image { .. } => ("image", Value::Null),
            BlockKind::Html(_) => ("html", Value::Null),
            BlockKind::Field { id, .. } => ("field", json!({"field": id})),
            BlockKind::Annotation {
                target,
                text,
                field,
                ..
            } => (
                "annotation",
                json!({"target": [target.start, target.end], "text": text, "field": field}),
            ),
            BlockKind::FootnoteDef { label, .. } => ("footnote", json!({"label": label})),
        };
        let mut entry = json!({
            "kind": kind,
            "start": block.src.start,
            "end": block.src.end,
            "lineStart": line_of(source, block.src.start),
            "lineEnd": line_of(source, block.src.end.saturating_sub(1).max(block.src.start)),
            "depth": depth,
        });
        if let (Value::Object(entry), Value::Object(extra)) = (&mut entry, extra) {
            entry.extend(extra);
        }
        out.push(entry);
        match &block.kind {
            BlockKind::Quote { blocks, .. } | BlockKind::FootnoteDef { blocks, .. } => {
                flatten(blocks, source, depth + 1, out)
            }
            BlockKind::List { items, .. } => {
                for item in items {
                    flatten(&item.blocks, source, depth + 1, out);
                }
            }
            _ => {}
        }
    }
}
