//! The README's images (docs/images), made from scratch: a demo in a throwaway folder (three
//! projects, boussole, phare-web and ancre-api, with their accounts), Claude, Gemini and Codex played
//! by the stand-ins of tests/fixtures following tests/fixtures/demo/script.json, each window then
//! framed on a dark backdrop. Nothing of the machine's own folders shows.
//!
//! `cargo build -p capitaine --features headless --bins && cargo run -p capitaine --features headless --bin readme-shots -- docs/images`

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use capitaine::workspace::Workspace;
use gpui_kit::*;
use image::{Rgba, RgbaImage, imageops};
use store::session::AgentKind;
use ui::{icons, theme};

/// The window, in points; captured at twice that.
const WINDOW: (f32, f32) = (1440., 900.);
/// The framed image: its width, and the margin around the window.
const CANVAS_WIDTH: u32 = 1800;
const MARGIN: u32 = 72;

fn settle(cx: &mut HeadlessAppContext, real: Duration) {
    let step = Duration::from_millis(50);
    let mut waited = Duration::ZERO;
    while waited < real {
        std::thread::sleep(step);
        waited += step;
        cx.advance_clock(step);
        cx.run_until_parked();
    }
}

fn capture(cx: &mut HeadlessAppContext, window: AnyWindowHandle) -> RgbaImage {
    cx.update_window(window, |_, window, _| window.refresh()).ok();
    cx.run_until_parked();
    cx.capture_screenshot(window).expect("capture")
}

/// A stand-in built next to this tool.
fn fixture(name: &str) -> PathBuf {
    let path = std::env::current_exe().expect("exécutable").with_file_name(name);
    assert!(path.exists(), "{} introuvable : lance d’abord `cargo build --features headless --bins`", path.display());
    path
}

fn demo_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo").join(name)
}

fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn git(repo: &Path, args: &[&str]) {
    let ok = std::process::Command::new("git").args(args).current_dir(repo).output().unwrap().status.success();
    assert!(ok, "git {args:?}");
}

/// A repository with `files` committed, then `changes` left in the working tree.
fn repo(root: &Path, files: &[(&str, &str)], changes: &[(&str, &str)]) {
    std::fs::create_dir_all(root).unwrap();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.name", "Marin"]);
    git(root, &["config", "user.email", "marin@boussole.dev"]);
    write(root, files);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "Première version"]);
    write(root, changes);
}

const TIDES: &str = "//! La marée d'un port à une heure donnée, par la méthode harmonique.\n\nuse crate::route::{Port, Time};\n\npub struct Tide {\n    pub height: f64,\n    pub rising: bool,\n}\n\npub fn tide_at(port: &Port, at: Time) -> Tide {\n    let height = harmonic(port, at);\n    Tide { height, rising: harmonic(port, at.plus_minutes(10)) > height }\n}\n\nfn harmonic(port: &Port, at: Time) -> f64 {\n    port.mean + port.m2.at(at) + port.s2.at(at)\n}\n";
const TIDES_NEW: &str = "//! La marée d'un port à une heure donnée, par la méthode harmonique.\n\nuse crate::route::{Port, Time};\n\npub struct Tide {\n    pub height: f64,\n    pub rising: bool,\n}\n\npub fn tide_at(port: &Port, at: Time) -> Tide {\n    let height = harmonic(port, at).max(0.0);\n    Tide { height, rising: harmonic(port, at.plus_minutes(10)) > height }\n}\n\n/// La marée à l'arrivée d'une étape : celle du port d'arrivée, à l'heure prévue.\npub fn arrival_tide(leg: &crate::route::Leg) -> Tide {\n    tide_at(&leg.to, leg.arrival_time())\n}\n\npub fn tide_label(tide: &Tide) -> String {\n    let way = if tide.rising { \"montante\" } else { \"descendante\" };\n    format!(\"{way} ({:+.1} m)\", tide.height)\n}\n\nfn harmonic(port: &Port, at: Time) -> f64 {\n    port.mean + port.m2.at(at) + port.s2.at(at)\n}\n";
const LAYOUT: &str = "//! Le tableau de la route : une ligne par étape.\n\nuse crate::route::Leg;\n\npub fn leg_row(leg: &Leg) -> Row {\n    let mut row = Row::new();\n    row.cell(leg.name());\n    row.cell(format!(\"{:.0}°\", leg.heading()));\n    row.cell(format!(\"{:.1} nm\", leg.distance()));\n    row.cell(leg.duration());\n    row\n}\n";
const LAYOUT_NEW: &str = "//! Le tableau de la route : une ligne par étape, avec la marée à l'arrivée.\n\nuse crate::route::Leg;\nuse crate::route::tides::{arrival_tide, tide_label};\n\npub fn leg_row(leg: &Leg) -> Row {\n    let mut row = Row::new();\n    row.cell(leg.name());\n    row.cell(format!(\"{:.0}°\", leg.heading()));\n    row.cell(format!(\"{:.1} nm\", leg.distance()));\n    row.cell(leg.duration());\n    row.cell(tide_label(&arrival_tide(leg)));\n    row\n}\n";
const README: &str = "# Boussole\n\nUn planificateur de navigation côtière : tu traces ta route, Boussole calcule **le cap, la distance, la durée** et **la marée** à chaque étape.\n\n## Démarrer\n\n```bash\ncargo run -- route exemples/brest-belle-ile.toml\n```\n\n## Ce que calcule Boussole\n\n| Étape | Ce qui est calculé |\n|---|---|\n| Cap | l'angle vrai entre deux points, corrigé de la déclinaison |\n| Distance | l'orthodromie, en milles nautiques |\n| Durée | à la vitesse moyenne du bateau, ou selon ses polaires |\n| Marée | la hauteur d'eau à l'arrivée, par la méthode harmonique |\n\n> Les constantes harmoniques viennent du SHOM. Elles ne remplacent pas les annuaires officiels.\n\n## Exporter\n\n- en **GPX**, pour les traceurs et les applis de navigation ;\n- en **PDF**, pour la feuille de route à bord.\n";

fn setup(base: &Path) -> PathBuf {
    let home = base.join("home");
    let projects = home.join("Projets");
    let bin = home.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();

    // The agents, installed as usual: the stand-ins under their names.
    for (name, stand_in) in
        [("claude", "fake-agent"), ("gemini", "fake-acp"), ("codex", "fake-acp"), ("codex-acp", "fake-acp")]
    {
        symlink(fixture(stand_in), bin.join(name)).unwrap();
    }
    let claude_chat = home.join(".local/share/claude/versions/2.1.330");
    std::fs::create_dir_all(claude_chat.parent().unwrap()).unwrap();
    symlink(fixture("fake-claude"), &claude_chat).unwrap();

    // Their accounts, as each one keeps it.
    let claims = serde_json::json!({"email": "marin@boussole.dev", "https://api.openai.com/auth": {"chatgpt_plan_type": "plus"}});
    let payload = {
        use base64::Engine as _;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
    };
    write(
        &home,
        &[
            (".claude/.credentials.json", r#"{"claudeAiOauth": {"accessToken": "demo", "expiresAt": 4102444800000}}"#),
            (
                ".claude/.claude.json",
                r#"{"oauthAccount": {"emailAddress": "marin@boussole.dev", "organizationName": "Boussole"}}"#,
            ),
            (".gemini/oauth_creds.json", "{}"),
            (".gemini/google_accounts.json", r#"{"active": "marin.boussole@gmail.com", "old": []}"#),
            (".codex/auth.json", &format!(r#"{{"auth_mode": "chatgpt", "tokens": {{"id_token": "x.{payload}.y"}}}}"#)),
            // A plain prompt in the terminals.
            (".zshrc", "PROMPT='%F{179}⚓%f %F{75}%1~%f %F{244}›%f '\nunsetopt PROMPT_SP\n"),
            (".bashrc", "PS1='\\[\\e[38;5;179m\\]⚓\\[\\e[0m\\] \\[\\e[38;5;75m\\]\\W\\[\\e[0m\\] › '\n"),
            (".bash_profile", "source ~/.bashrc\n"),
            (".profile", ". ~/.bashrc\n"),
        ],
    );
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    std::fs::write(
        base.join("usage.json"),
        serde_json::json!({
            "five_hour": {"utilization": 38, "resets_at": now + 2 * 3600 + 31 * 60},
            "seven_day": {"utilization": 21, "resets_at": now + 3 * 86_400},
        })
        .to_string(),
    )
    .unwrap();

    repo(
        &projects.join("boussole"),
        &[
            ("Cargo.toml", "[package]\nname = \"boussole\"\nversion = \"0.4.0\"\nedition = \"2024\"\n"),
            ("README.md", README),
            (
                "CLAUDE.md",
                "# Boussole\n\nRust, édition 2024. Les distances sont en milles nautiques, les caps en degrés vrais.\nLance `cargo test --all` avant de rendre la main.\n",
            ),
            ("src/main.rs", "mod app;\nmod route;\n\nfn main() {\n    app::run();\n}\n"),
            (
                "src/route/mod.rs",
                "pub mod planner;\npub mod tides;\n\npub struct Waypoint {\n    pub lat: f64,\n    pub lon: f64,\n}\n",
            ),
            (
                "src/route/planner.rs",
                "//! Les étapes d'une route, et l'heure d'arrivée à chacune.\n\npub fn arrival_time(leg: &Leg, start: Time) -> Time {\n    start.plus_hours(leg.distance() / leg.speed())\n}\n",
            ),
            ("src/route/tides.rs", TIDES),
            ("src/app/layout.rs", LAYOUT),
            (
                ".claude/skills/maree/SKILL.md",
                "---\nname: maree\ndescription: Calcule la hauteur d'eau d'un port à une heure donnée, avec les constantes du SHOM.\n---\n\nUtilise `route::tides::tide_at`.\n",
            ),
            (
                ".claude/agents/relecteur.md",
                "---\nname: relecteur\ndescription: Relit un diff de Boussole : unités, arrondis, cas de la marée basse.\n---\n\nTu relis le code de navigation.\n",
            ),
            (
                ".claude/commands/release.md",
                "---\ndescription: Prépare une version : changelog, numéro, tag.\n---\n\nPrépare la version $ARGUMENTS.\n",
            ),
        ],
        &[
            ("src/route/tides.rs", TIDES_NEW),
            ("src/app/layout.rs", LAYOUT_NEW),
            ("src/gpx.rs", "//! Une route au format GPX 1.1.\n"),
        ],
    );
    repo(
        &projects.join("phare-web"),
        &[
            ("package.json", "{\n  \"name\": \"phare-web\",\n  \"private\": true\n}\n"),
            (
                "src/theme.css",
                ":root {\n  --bg: #0b1220;\n  --text: #e6e9ef;\n  --text-muted: #6b7280;\n  --focus: transparent;\n}\n",
            ),
        ],
        &[(
            "src/theme.css",
            ":root {\n  --bg: #0b1220;\n  --text: #e6e9ef;\n  --text-muted: #9aa3b2;\n  --focus: #e2b04f;\n  --focus-width: 2px;\n}\n",
        )],
    );
    repo(
        &projects.join("ancre-api"),
        &[
            ("app/routes.py", "from fastapi import APIRouter\n\nrouter = APIRouter()\n"),
            ("openapi.yaml", "openapi: 3.1.0\n"),
        ],
        &[],
    );

    // SAFETY: set before the app starts any thread.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("SHELL", "/bin/bash");
        std::env::set_var("CAPITAINE_DATA_DIR", base.join("donnees"));
        std::env::set_var("CLAUDE_CONFIG_DIR", home.join(".claude"));
        std::env::set_var("CAPITAINE_CLAUDE_BIN", &claude_chat);
        std::env::set_var("CAPITAINE_USAGE_FIXTURE", base.join("usage.json"));
        std::env::set_var("PATH", format!("{}:/usr/local/bin:/usr/bin:/bin", bin.display()));
        std::env::set_var("FAKE_CLAUDE_SCRIPT", demo_file("script.json"));
        std::env::set_var("FAKE_ACP_SCRIPT", demo_file("script.json"));
        std::env::set_var("FAKE_ACP_SCREEN", demo_file("gemini-screen.txt"));
        std::env::set_var("FAKE_AGENT_SCREEN", demo_file("claude-screen.txt"));
        std::env::set_var("FAKE_AGENT_TITLE", "Tests des traversées de nuit");
        std::env::set_var("FAKE_AGENT_SUBAGENTS", "Lire les cas limites|Écrire les tests de nuit");
        std::env::set_var("FAKE_AGENT_STOP", "subagents");
        std::env::set_var("FAKE_AGENT_STEP_MS", "700");
    }
    projects
}

// ---- Framing ------------------------------------------------------------------------------------

/// The backdrop: neutral on the left, navy on the right, darker below.
fn backdrop(width: u32, height: u32) -> RgbaImage {
    let corners = [[47., 49., 52.], [21., 38., 65.], [18., 21., 25.], [13., 29., 56.]];
    RgbaImage::from_fn(width, height, |x, y| {
        let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
        let mix = |c: usize| {
            let top = corners[0][c] * (1. - u) + corners[1][c] * u;
            let bottom = corners[2][c] * (1. - u) + corners[3][c] * u;
            (top * (1. - v) + bottom * v) as u8
        };
        Rgba([mix(0), mix(1), mix(2), 255])
    })
}

/// Distance from a point to a rounded rectangle's edge (negative inside).
fn rounded_distance(x: f32, y: f32, width: f32, height: f32, radius: f32) -> f32 {
    let qx = (x - width / 2.).abs() - (width / 2. - radius);
    let qy = (y - height / 2.).abs() - (height / 2. - radius);
    let outside = (qx.max(0.).powi(2) + qy.max(0.).powi(2)).sqrt();
    outside + qx.max(qy).min(0.) - radius
}

/// Draws `shot` scaled to `width` at (x, y) on `canvas`: rounded corners, a fine light edge, a soft shadow.
fn place(canvas: &mut RgbaImage, shot: &RgbaImage, x: u32, y: u32, width: u32) {
    let height = (shot.height() as f32 * width as f32 / shot.width() as f32).round() as u32;
    let scaled = imageops::resize(shot, width, height, imageops::FilterType::Lanczos3);
    let radius = width as f32 * 0.012;
    let (w, h) = (width as f32, height as f32);
    let spread = 40.;
    let (x0, y0) = (x.saturating_sub(spread as u32), y.saturating_sub(spread as u32));
    let (x1, y1) =
        ((x + width + spread as u32 + 12).min(canvas.width()), (y + height + spread as u32 + 12).min(canvas.height()));
    for cy in y0..y1 {
        for cx in x0..x1 {
            let (px, py) = (cx as f32 - x as f32 + 0.5, cy as f32 - y as f32 + 0.5);
            let d = rounded_distance(px, py, w, h, radius);
            let back = *canvas.get_pixel(cx, cy);
            let blend = |a: Rgba<u8>, b: [f32; 3], t: f32| {
                let c = |i: usize| (a[i] as f32 * (1. - t) + b[i] * t) as u8;
                Rgba([c(0), c(1), c(2), 255])
            };
            if d > 0. {
                // The shadow, a little below the window.
                let shadow = rounded_distance(px, py - 10., w, h, radius).max(0.);
                let t = 0.45 * (-shadow / 18.).exp();
                canvas.put_pixel(cx, cy, blend(back, [4., 7., 12.], t));
            }
            if d < 1. {
                let inside = cx.saturating_sub(x).min(width - 1);
                let row = cy.saturating_sub(y).min(height - 1);
                let p = scaled.get_pixel(inside, row);
                let mut color = [p[0] as f32, p[1] as f32, p[2] as f32];
                // The edge: a light line one pixel wide.
                if d > -1.5 {
                    color = color.map(|c| c * 0.55 + 120. * 0.45);
                }
                let coverage = (0.5 - d).clamp(0., 1.);
                let base = *canvas.get_pixel(cx, cy);
                canvas.put_pixel(cx, cy, blend(base, color, coverage));
            }
        }
    }
}

/// One window, framed.
fn framed(shot: &RgbaImage) -> RgbaImage {
    let width = CANVAS_WIDTH - 2 * MARGIN;
    let height = (shot.height() as f32 * width as f32 / shot.width() as f32).round() as u32;
    let mut canvas = backdrop(CANVAS_WIDTH, height + 2 * MARGIN);
    place(&mut canvas, shot, MARGIN, MARGIN, width);
    canvas
}

/// Four windows, two by two.
fn grid(shots: &[RgbaImage]) -> RgbaImage {
    let gap = 42;
    let width = (CANVAS_WIDTH - 2 * MARGIN - gap) / 2;
    let height = (shots[0].height() as f32 * width as f32 / shots[0].width() as f32).round() as u32;
    let mut canvas = backdrop(CANVAS_WIDTH, 2 * height + gap + 2 * MARGIN);
    for (i, shot) in shots.iter().enumerate() {
        let (col, row) = (i as u32 % 2, i as u32 / 2);
        place(&mut canvas, shot, MARGIN + col * (width + gap), MARGIN + row * (height + gap), width);
    }
    canvas
}

fn save(image: &RgbaImage, out: &Path, name: &str) {
    let path = out.join(format!("{name}.png"));
    image::DynamicImage::ImageRgba8(image.clone()).to_rgb8().save(&path).expect("écriture du PNG");
    println!("{}", path.display());
}

// ---- The demo -----------------------------------------------------------------------------------

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "docs/images".into()));
    std::fs::create_dir_all(&out).unwrap();
    let base = std::env::temp_dir().join(format!("capitaine-readme-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let projects = setup(&base);

    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(
        text_system,
        Arc::new(icons::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.allow_parking();
    cx.update(capitaine::init);
    let mut workspace = None;
    let window = cx
        .open_window(size(px(WINDOW.0), px(WINDOW.1)), |window, cx| {
            theme::install(window, cx);
            let view = cx.new(|cx| Workspace::new(window, cx));
            workspace = Some(view.clone());
            cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
        })
        .expect("fenêtre");
    let window: AnyWindowHandle = window.into();
    let ws = workspace.unwrap();
    settle(&mut cx, Duration::from_millis(1000));

    let on = |cx: &mut HeadlessAppContext, f: &dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)| {
        cx.update_window(window, |_, window, cx| ws.update(cx, |ws, cx| f(ws, window, cx))).unwrap();
    };
    for name in ["boussole", "phare-web", "ancre-api"] {
        let path = projects.join(name);
        on(&mut cx, &|ws, window, cx| ws.add_project_path(&path, window, cx));
    }
    settle(&mut cx, Duration::from_millis(500));

    // A chat of `kind` in the active project, given `task`; returns its pane.
    let chat = |cx: &mut HeadlessAppContext, kind: AgentKind, task: &str| -> String {
        on(cx, &|ws, window, cx| ws.new_agent_of(kind, true, window, cx));
        settle(cx, Duration::from_millis(300));
        let chat = cx.update(|cx| ws.read(cx).active_chat()).expect("chat");
        let task = task.to_string();
        cx.update(|cx| chat.update(cx, |c, cx| c.send(&task, cx)));
        cx.update(|cx| ws.read(cx).active_pane_id()).expect("panneau")
    };

    // boussole: Gemini writes the GPX export, Claude next to it in a terminal; Claude asks about the
    // polars; Claude waits to run the tests (the hero).
    on(&mut cx, &|ws, window, cx| ws.select_project_named("boussole", window, cx));
    let gemini = chat(&mut cx, AgentKind::Gemini, "Ajoute l'export GPX de la route");
    settle(&mut cx, Duration::from_millis(1500));
    on(&mut cx, &|ws, window, cx| {
        ws.split_active(store::layout::SplitDirection::Row, Some("claude".into()), window, cx)
    });
    settle(&mut cx, Duration::from_millis(3500));
    chat(&mut cx, AgentKind::Claude, "Prends en compte les polaires du bateau");
    settle(&mut cx, Duration::from_millis(1500));
    let hero = chat(&mut cx, AgentKind::Claude, "Affiche la marée à l'arrivée de chaque étape");
    settle(&mut cx, Duration::from_millis(2000));

    // phare-web: Codex fixed the dark theme's contrast. ancre-api: Gemini, started by hand in a terminal.
    on(&mut cx, &|ws, window, cx| ws.select_project_named("phare-web", window, cx));
    chat(&mut cx, AgentKind::Codex, "Corrige le contraste du thème sombre");
    settle(&mut cx, Duration::from_millis(2000));
    on(&mut cx, &|ws, window, cx| ws.select_project_named("ancre-api", window, cx));
    on(&mut cx, &|ws, window, cx| ws.open_tab(Some("gemini".into()), window, cx));
    settle(&mut cx, Duration::from_millis(1500));
    let terminal = cx.update(|cx| ws.read(cx).active_pane_id()).expect("terminal");
    on(&mut cx, &|ws, window, cx| ws.rename_for_test(&terminal, false, "Vérifie les routes de l'API", window, cx));
    // The terminals' processes are looked through every 3 s.
    settle(&mut cx, Duration::from_millis(4000));

    // The hero: Claude waiting to run the tests, Git on the right.
    let show = |cx: &mut HeadlessAppContext, pane: &str| {
        let pane = pane.to_string();
        on(cx, &|ws, window, cx| {
            ws.select_project_named("boussole", window, cx);
            ws.click_agent(&pane, window, cx);
        });
    };
    show(&mut cx, &hero);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_right_panel(true, cx)));
    settle(&mut cx, Duration::from_millis(2500));
    let hero_shot = capture(&mut cx, window);
    save(&framed(&hero_shot), &out, "hero");

    // The four themes, on the same window.
    let mut themed = vec![hero_shot];
    for id in ["abysses", "graphite", "clair"] {
        cx.update(|cx| theme::set(id, cx));
        settle(&mut cx, Duration::from_millis(400));
        themed.push(capture(&mut cx, window));
    }
    cx.update(|cx| theme::set(theme::THEMES[0].id, cx));
    save(&grid(&themed), &out, "themes");

    // Ctrl K over it.
    on(&mut cx, &|ws, window, cx| ws.show_palette("", window, cx));
    settle(&mut cx, Duration::from_millis(800));
    save(&framed(&capture(&mut cx, window)), &out, "palette");
    on(&mut cx, &|ws, window, cx| ws.show_palette("", window, cx));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_right_panel(false, cx)));

    // Side by side: Gemini's chat and Claude in a terminal.
    show(&mut cx, &gemini);
    settle(&mut cx, Duration::from_millis(1200));
    save(&framed(&capture(&mut cx, window)), &out, "split");

    // The home screen.
    on(&mut cx, &|ws, window, cx| ws.show_home(window, cx));
    settle(&mut cx, Duration::from_millis(1200));
    save(&framed(&capture(&mut cx, window)), &out, "home");

    // The Git review, a comment on a line.
    show(&mut cx, &hero);
    on(&mut cx, &|ws, window, cx| ws.show_review(window, cx));
    settle(&mut cx, Duration::from_millis(2500));
    if let Some(diff) = cx.update(|cx| ws.read(cx).review_diff()) {
        cx.update_window(window, |_, window, cx| {
            diff.update(cx, |d, cx| {
                d.comment_line(12, "Affiche « — » quand le port n'a pas de constantes de marée.", window, cx)
            })
        })
        .unwrap();
    }
    settle(&mut cx, Duration::from_millis(800));
    save(&framed(&capture(&mut cx, window)), &out, "review");

    // The editor: the README in preview, the explorer on the right.
    show(&mut cx, &hero);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.show_files(cx)));
    on(&mut cx, &|ws, window, cx| ws.open_project_file("README.md", window, cx));
    settle(&mut cx, Duration::from_millis(1500));
    if let Some(editor) = cx.update(|cx| ws.read(cx).active_editor()) {
        cx.update(|cx| editor.update(cx, |e, cx| e.toggle_preview(cx)));
    }
    settle(&mut cx, Duration::from_millis(1500));
    save(&framed(&capture(&mut cx, window)), &out, "editor");
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_right_panel(false, cx)));

    // The Skills et agents page, and the accounts.
    on(&mut cx, &|ws, window, cx| ws.show_page(true, window, cx));
    settle(&mut cx, Duration::from_millis(2000));
    save(&framed(&capture(&mut cx, window)), &out, "skills");
    cx.update(|cx| ws.update(cx, |ws, cx| ws.show_accounts(cx)));
    settle(&mut cx, Duration::from_millis(1500));
    save(&framed(&capture(&mut cx, window)), &out, "accounts");

    cx.update(|cx| cx.quit());
    let _ = std::fs::remove_dir_all(&base);
}
