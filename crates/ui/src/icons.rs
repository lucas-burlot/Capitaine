//! Icons: Lucide's, bundled with the app (only the ones it uses), drawn as SVGs.

use gpui_kit::*;
use std::borrow::Cow;

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        GitBranch,
        FolderPlus,
        Trash,
        Pencil,
        MessageSquare,
        Sparkles,
        Columns2,
        Rows2,
        FilePen,
        Container,
        ShieldAlert,
        CircleQuestionMark,
        Hourglass,
        CircleDot,
        Archive,
        ListChecks,
        ClipboardList,
        FilePlus,
        FolderSearch,
        Plug,
        Wrench,
        Image,
        ListTree,
        List,
        GitMerge,
        GitPullRequest,
        GitPullRequestDraft,
        GitPullRequestClosed,
        GitPullRequestCreate,
        FolderTree,
        Settings,
        Keyboard,
        Palette,
        Terminal,
        Search,
        RotateCcw,
        Square,
        Play,
        ScrollText,
        ExternalLink,
        FileText,
        BookOpen,
        SquareSlash,
        ArrowUpRight,
        X,
        Check,
        HeartPulse,
        Bot,
        Table,
        Shrink,
        AlarmClock
    ]
);

const LOGO: &[u8] = include_bytes!("../../../assets/icon.svg");

// The agents' marks, one color each (Claude's and OpenAI's from their brand glyphs).
const AGENT_LOGOS: [(&str, &[u8]); 3] = [
    ("claude", include_bytes!("../assets/agents/claude.svg")),
    ("gemini", include_bytes!("../assets/agents/gemini.svg")),
    ("codex", include_bytes!("../assets/agents/codex.svg")),
];

/// The kit's default icons, the extra ones above, and the app's logo.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if path == "capitaine/logo.svg" {
            return Ok(Some(Cow::Borrowed(LOGO)));
        }
        if let Some(name) = path.strip_prefix("agents/").and_then(|p| p.strip_suffix(".svg"))
            && let Some((_, bytes)) = AGENT_LOGOS.iter().find(|(n, _)| *n == name)
        {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(name) = path.strip_prefix("file-icons/") {
            return Ok(crate::file_icons::FileIconAssets::get(name).map(|f| f.data));
        }
        // The kit's own source errors (rather than answering None) for paths it doesn't have.
        if let Ok(Some(found)) = gpui_kit::assets::Assets.load(path) {
            return Ok(Some(found));
        }
        ExtraIcons.load(path)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path).unwrap_or_default();
        all.extend(ExtraIcons.list(path)?);
        Ok(all)
    }
}

pub fn icon(name: &str) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .flex_shrink_0()
        .size(px(14.))
        .text_color(crate::theme::muted())
}

pub fn logo() -> Img {
    img("capitaine/logo.svg").flex_shrink_0()
}

/// The mark of the agent an app id names (`claude-code`, `gemini`, `codex`), in its color; None for
/// an agent without one.
pub fn agent_logo(app: &str) -> Option<Svg> {
    let (name, color) = match app {
        "claude-code" | "claude" => ("claude", rgb(0xD97757).into()),
        "gemini" => ("gemini", rgb(0x4E8CF7).into()),
        "codex" => ("codex", crate::theme::fg()),
        _ => return None,
    };
    Some(svg().path(SharedString::from(format!("agents/{name}.svg"))).flex_shrink_0().size(px(14.)).text_color(color))
}
