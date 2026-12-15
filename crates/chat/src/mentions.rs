//! Rich mentions: `@diff`, `@commit`, `@terminal`, `@issue:42`, `@url:https://…`. Capitaine reads
//! what they name when the message is sent and hands it to Claude along with the message, in a
//! text block of its own that the transcript doesn't show.

use std::io::Read;
use std::time::Duration;

/// What's around each mention's content in the message to Claude.
pub const CONTEXT_OPEN: &str = "<capitaine-context>";
pub const CONTEXT_CLOSE: &str = "</capitaine-context>";

/// Past this, a mention's content is cut (a huge diff would fill the context on its own).
const MAX_CHARS: usize = 60_000;
pub const TERMINAL_LINES: usize = 400;
const URL_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_URL_BYTES: u64 = 4 * 1024 * 1024;

/// The project's terminals, as the workspace sees them: the chat can't reach them by itself.
pub trait Terminals {
    /// The project's terminals, the closest to the chat first: (number, label).
    fn list(&self, cx: &gpui_kit::App) -> Vec<(u32, String)>;
    /// What terminal `number` shows, as plain text.
    fn read(&self, number: u32, cx: &gpui_kit::App) -> Option<String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mention {
    /// The uncommitted changes, or since the branch left `base`.
    Diff(Option<String>),
    /// The last commit, or this one.
    Commit(Option<String>),
    /// The closest terminal, or this one (by number).
    Terminal(Option<u32>),
    Issue(u64),
    Url(String),
}

impl Mention {
    /// How it's written in a message.
    pub fn token(&self) -> String {
        match self {
            Mention::Diff(None) => "@diff".into(),
            Mention::Diff(Some(base)) => format!("@diff:{base}"),
            Mention::Commit(None) => "@commit".into(),
            Mention::Commit(Some(rev)) => format!("@commit:{rev}"),
            Mention::Terminal(None) => "@terminal".into(),
            Mention::Terminal(Some(n)) => format!("@terminal:{n}"),
            Mention::Issue(n) => format!("@issue:{n}"),
            Mention::Url(url) => format!("@url:{url}"),
        }
    }
}

/// The kinds offered when `@` is typed: (what's inserted, what it does).
pub const KINDS: [(&str, &str); 8] = [
    ("@diff", "Tes modifications non commitées"),
    ("@diff:", "Ce qui a changé depuis une branche…"),
    ("@commit", "Le dernier commit"),
    ("@commit:", "Un commit précis…"),
    ("@terminal", "Ce qu’affiche le terminal le plus proche"),
    ("@terminal:", "Ce qu’affiche un terminal précis…"),
    ("@issue:", "Une issue GitHub…"),
    ("@url:", "Le texte d’une page web…"),
];

/// The rich mentions of `text`, each once, in order. A word that's also a path in `cwd` (a folder
/// named `diff`) stays a file mention.
pub fn parse(text: &str, cwd: &str) -> Vec<Mention> {
    let mut out: Vec<Mention> = Vec::new();
    for word in text.split_whitespace() {
        let Some(body) = word.strip_prefix('@') else { continue };
        if !body.contains(':') && std::path::Path::new(cwd).join(trim_punctuation(body)).exists() {
            continue;
        }
        if let Some(mention) = parse_word(body)
            && !out.contains(&mention)
        {
            out.push(mention);
        }
    }
    out
}

/// What usually follows a word in a sentence: "regarde @diff, puis…".
fn trim_punctuation(word: &str) -> &str {
    word.trim_end_matches([',', ';', '!', '?', ')', ']', '»', '"', '\'', '.', ':'])
}

fn parse_word(body: &str) -> Option<Mention> {
    if body.starts_with("http://") || body.starts_with("https://") {
        return Some(Mention::Url(trim_punctuation(body).to_string()));
    }
    if let Some(url) = body.strip_prefix("url:") {
        let url = trim_punctuation(url);
        return (url.starts_with("http://") || url.starts_with("https://")).then(|| Mention::Url(url.to_string()));
    }
    let body = trim_punctuation(body);
    let (kind, arg) = match body.split_once([':', '#']) {
        Some((kind, arg)) => (kind, Some(arg)),
        None => (body, None),
    };
    match (kind, arg) {
        ("diff", None) => Some(Mention::Diff(None)),
        ("diff", Some(base)) => is_rev(base).then(|| Mention::Diff(Some(base.to_string()))),
        ("commit", None) => Some(Mention::Commit(None)),
        ("commit", Some(rev)) => is_rev(rev).then(|| Mention::Commit(Some(rev.to_string()))),
        ("terminal", None) => Some(Mention::Terminal(None)),
        ("terminal", Some(n)) => n.parse().ok().map(|n| Mention::Terminal(Some(n))),
        ("issue", Some(n)) => n.trim_start_matches('#').parse().ok().map(Mention::Issue),
        _ => None,
    }
}

/// A branch, tag or commit git can be given without it being read as an option.
fn is_rev(rev: &str) -> bool {
    !rev.is_empty()
        && !rev.starts_with('-')
        && !rev.contains("..")
        && rev.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/' | '.' | '~' | '^'))
}

/// What a mention names, read now: Err says why it couldn't be. Terminals are read by the caller
/// (they live in the app, not on disk).
pub fn resolve(mention: &Mention, cwd: &str) -> Result<String, String> {
    match mention {
        Mention::Diff(base) => diff(cwd, base.as_deref()),
        Mention::Commit(rev) => {
            let rev = rev.as_deref().unwrap_or("HEAD");
            let format = "--format=commit %H%nAuteur : %an%nDate : %ad%n%n%B";
            git::git(cwd, &["show", "--stat", "--patch", format, rev, "--"])
                .ok_or_else(|| format!("commit « {rev} » introuvable"))
        }
        Mention::Issue(number) => git::github::issue(cwd, *number),
        Mention::Url(url) => fetch(url),
        Mention::Terminal(_) => Err("terminal introuvable".into()),
    }
}

fn diff(cwd: &str, base: Option<&str>) -> Result<String, String> {
    let from = match base {
        Some(base) => git::git(cwd, &["merge-base", base, "HEAD"])
            .map(|s| s.trim().to_string())
            .ok_or_else(|| format!("branche « {base} » introuvable"))?,
        None => "HEAD".to_string(),
    };
    let patch = git::git(cwd, &["diff", &from, "--"])
        // A repository without a commit yet: what's staged and what isn't.
        .or_else(|| (base.is_none()).then(|| git::git(cwd, &["diff", "--cached"])).flatten())
        .ok_or("pas un dépôt git")?;
    let untracked = git::git(cwd, &["ls-files", "--others", "--exclude-standard"]).unwrap_or_default();
    let mut out = String::new();
    if let Some(stat) = git::git(cwd, &["diff", "--stat", &from, "--"]).filter(|s| !s.trim().is_empty()) {
        out.push_str(&stat);
        out.push('\n');
    }
    out.push_str(&patch);
    if !untracked.trim().is_empty() {
        out.push_str("\nFichiers nouveaux, pas encore suivis par git :\n");
        out.push_str(&untracked);
    }
    if out.trim().is_empty() {
        out = match base {
            Some(base) => format!("Aucune différence avec {base}."),
            None => "Aucune modification non commitée.".into(),
        };
    }
    Ok(out)
}

/// The page at `url` as text: HTML loses its tags, other text stays as it is.
fn fetch(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new().timeout(URL_TIMEOUT).build();
    let response = agent.get(url).set("User-Agent", "Capitaine").call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("la page a répondu HTTP {code}"),
        e => e.to_string(),
    })?;
    let kind = response.content_type().to_lowercase();
    let textual = kind.starts_with("text/") || kind.contains("json") || kind.contains("xml") || kind.is_empty();
    if !textual {
        return Err(format!("ce n’est pas du texte ({kind})"));
    }
    let mut bytes = Vec::new();
    response.into_reader().take(MAX_URL_BYTES).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let body = String::from_utf8_lossy(&bytes);
    Ok(if kind.contains("html") || (kind.is_empty() && body.trim_start().starts_with('<')) {
        html_to_text(&body)
    } else {
        body.into_owned()
    })
}

/// The readable text of an HTML page: its title, then its text, with line breaks where blocks end.
pub fn html_to_text(html: &str) -> String {
    const SKIPPED: [&str; 7] = ["script", "style", "noscript", "svg", "template", "iframe", "head"];
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    if let Some(start) = lower.find("<title")
        && let Some(open_end) = lower[start..].find('>')
        && let Some(end) = lower[start..].find("</title>")
        && open_end < end
    {
        let title = decode_entities(html[start + open_end + 1..start + end].trim());
        if !title.is_empty() {
            out.push_str(&format!("# {title}\n\n"));
        }
    }
    // The source's own line breaks mean nothing outside <pre>.
    let mut in_pre = 0usize;
    let push_text = |out: &mut String, text: &str, in_pre: usize| {
        let text = decode_entities(text);
        if in_pre > 0 { out.push_str(&text) } else { out.push_str(&text.replace(['\n', '\r', '\t'], " ")) }
    };
    let mut at = 0;
    while at < html.len() {
        let Some(lt) = html[at..].find('<').map(|i| at + i) else {
            push_text(&mut out, &html[at..], in_pre);
            break;
        };
        push_text(&mut out, &html[at..lt], in_pre);
        if lower[lt..].starts_with("<!--") {
            at = lower[lt..].find("-->").map_or(html.len(), |i| lt + i + 3);
            continue;
        }
        let Some(gt) = html[lt..].find('>').map(|i| lt + i) else { break };
        let tag = &lower[lt + 1..gt];
        let closing = tag.starts_with('/');
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        at = gt + 1;
        if !closing && SKIPPED.contains(&name.as_str()) && !tag.ends_with('/') {
            let end = format!("</{name}");
            at = lower[at..].find(&end).map_or(html.len(), |i| at + i);
            at = lower[at..].find('>').map_or(html.len(), |i| at + i + 1);
            continue;
        }
        if name == "pre" {
            in_pre = if closing { in_pre.saturating_sub(1) } else { in_pre + 1 };
        }
        if is_block(&name) {
            if !out.trim_end_matches(' ').ends_with('\n') {
                out.push('\n');
            }
            if name == "li" && !closing {
                out.push_str("- ");
            }
        } else if matches!(name.as_str(), "td" | "th") {
            out.push(' ');
        }
    }
    tidy(&out)
}

/// Tags that end a line of text.
fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "br"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "table"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "nav"
            | "aside"
            | "main"
            | "pre"
            | "blockquote"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "hr"
    )
}

/// One space between words, at most one blank line between paragraphs.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(&line);
    }
    out
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let decoded = rest[1..].find(';').filter(|end| *end <= 10).and_then(|end| {
            let name = &rest[1..1 + end];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => match name.strip_prefix("#x").or(name.strip_prefix("#X")) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok().and_then(char::from_u32),
                    None => name.strip_prefix('#').and_then(|d| d.parse().ok()).and_then(char::from_u32),
                },
            }?;
            Some((c, end + 2))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Cuts `text` to what Claude is given, saying so.
fn capped(text: &str) -> String {
    if text.chars().count() <= MAX_CHARS {
        return text.trim_end().to_string();
    }
    let cut: String = text.chars().take(MAX_CHARS).collect();
    format!("{}\n[… coupé : {} caractères de plus]", cut.trim_end(), text.chars().count() - MAX_CHARS)
}

/// The text block that goes before the message: each mention's content, under its name.
pub fn context_block(resolved: &[(String, Result<String, String>)]) -> String {
    let mut out = format!(
        "{CONTEXT_OPEN}\nCe que nomment les mentions du message qui suit, lu par Capitaine au moment de l’envoi.\n"
    );
    for (token, content) in resolved {
        match content {
            Ok(text) => out.push_str(&format!("\n<mention name=\"{token}\">\n{}\n</mention>\n", capped(text))),
            Err(error) => out.push_str(&format!("\n<mention name=\"{token}\">\n(illisible : {error})\n</mention>\n")),
        }
    }
    out.push_str(CONTEXT_CLOSE);
    out
}

/// `text` without the context blocks Capitaine put in it (a message read back from the history).
pub fn strip_context(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(CONTEXT_OPEN) {
        out.push_str(&rest[..start]);
        match rest[start..].find(CONTEXT_CLOSE) {
            Some(end) => rest = &rest[start + end + CONTEXT_CLOSE.len()..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Short size for a notice: "12 ko".
pub fn size_label(text: &str) -> String {
    let len = text.len();
    if len < 1024 { format!("{len} o") } else { format!("{} ko", len.div_ceil(1024)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_mentions_from_a_message() {
        let text = "regarde @diff, @commit:abc123 et @terminal:2. Puis @issue:42 @issue#7 @url:https://ex.com/a?b=1 \
                    et https://pas-une-mention.com @https://ex.com/b. @fichier.rs @diff @commit:--exec=x @issue:";
        assert_eq!(
            parse(text, "/nonexistent"),
            vec![
                Mention::Diff(None),
                Mention::Commit(Some("abc123".into())),
                Mention::Terminal(Some(2)),
                Mention::Issue(42),
                Mention::Issue(7),
                Mention::Url("https://ex.com/a?b=1".into()),
                Mention::Url("https://ex.com/b".into()),
            ]
        );
        assert_eq!(parse("@commit @terminal @diff:main", "/nonexistent").len(), 3);
        assert_eq!(parse("mail@diff.fr", "/nonexistent"), vec![]);
    }

    #[test]
    fn a_folder_named_like_a_mention_stays_a_file() {
        let dir = std::env::temp_dir().join(format!("capitaine-mentions-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("terminal")).unwrap();
        let cwd = dir.to_string_lossy();
        assert_eq!(parse("@terminal @diff", &cwd), vec![Mention::Diff(None)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn turns_html_into_text() {
        let html = "<html><head><title>Doc &amp; co</title><style>p{}</style></head><body>\
                    <script>alert(1)</script><h1>Titre</h1><p>Un   <b>mot</b>&nbsp;ici &lt;3 &#233;t&#xE9;</p>\
                    <!-- caché --><ul><li>a</li><li>b</li></ul></body></html>";
        assert_eq!(html_to_text(html), "# Doc & co\n\nTitre\nUn mot ici <3 été\n- a\n- b");
        assert_eq!(decode_entities("a & b &unknown; &#x1F600;"), "a & b &unknown; 😀");
    }

    #[test]
    fn the_context_block_is_hidden_from_the_transcript() {
        let block =
            context_block(&[("@diff".into(), Ok("+ ligne".into())), ("@issue:3".into(), Err("gh introuvable".into()))]);
        assert!(block.contains("<mention name=\"@diff\">\n+ ligne\n</mention>"));
        assert!(block.contains("(illisible : gh introuvable)"));
        assert_eq!(strip_context(&format!("{block}\nexplique @diff")).trim(), "explique @diff");
        assert_eq!(strip_context("rien à cacher"), "rien à cacher");
        assert!(capped(&"x".repeat(MAX_CHARS + 5)).ends_with("[… coupé : 5 caractères de plus]"));
    }
}
