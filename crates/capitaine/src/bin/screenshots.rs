//! Renders the app headlessly and saves PNGs of a few scenes, to check the interface without a
//! display. `cargo build --features headless --bins`, then
//! `CAPITAINE_DATA_DIR=<dir with projects.json> cargo run --features headless --bin screenshots -- <out dir>`.
//! Claude is played by the stand-ins of tests/fixtures (`fake-claude`, `fake-agent`), built next to it.

use std::sync::Arc;
use std::time::Duration;

use capitaine::workspace::Workspace;
use gpui_kit::*;
use ui::{icons, theme};

/// Lets the shells (real processes) print, while the deterministic executor runs what they woke.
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

fn shot(cx: &mut HeadlessAppContext, window: AnyWindowHandle, dir: &std::path::Path, name: &str) {
    cx.update_window(window, |_, window, _| window.refresh()).ok();
    cx.run_until_parked();
    match cx.capture_screenshot(window) {
        Ok(image) => {
            let path = dir.join(format!("{name}.png"));
            image.save(&path).expect("écriture du PNG");
            println!("{}", path.display());
        }
        Err(error) => eprintln!("{name}: {error:#}"),
    }
}

/// A stand-in for Claude built next to this tool (`cargo build --features headless --bins`).
fn fixture(name: &str) -> std::path::PathBuf {
    let path =
        std::env::current_exe().expect("exécutable").with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    assert!(path.exists(), "{} introuvable : lance d’abord `cargo build --features headless --bins`", path.display());
    path
}

fn main() {
    // SAFETY: set before the app starts any thread.
    unsafe {
        std::env::set_var("CAPITAINE_CLAUDE_BIN", fixture("fake-claude"));
    }
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "screenshots".into()));
    std::fs::create_dir_all(&out).unwrap();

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
        .open_window(size(px(1400.), px(900.)), |window, cx| {
            theme::install(window, cx);
            let view = cx.new(|cx| Workspace::new(window, cx));
            workspace = Some(view.clone());
            cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
        })
        .expect("fenêtre");
    let window: AnyWindowHandle = window.into();
    let workspace = workspace.unwrap();
    settle(&mut cx, Duration::from_millis(1500));
    shot(&mut cx, window, &out, "01-empty-project");

    // A terminal with some colored output.
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |ws, cx| ws.open_tab(Some("printf '\\033[1;32mvert\\033[0m \\033[33mjaune\\033[0m \\033[44m bleu \\033[0m\\n'; ls --color=always /".into()), window, cx));
    })
    .unwrap();
    settle(&mut cx, Duration::from_millis(3000));
    shot(&mut cx, window, &out, "02-terminal");

    // An agent reporting its status (the fake one replays Claude Code's OSC 7501 sequence).
    let fake = fixture("fake-agent");
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.split_active(
                store::layout::SplitDirection::Row,
                Some(format!("FAKE_AGENT_STEP_MS=1200 '{}'", fake.display())),
                window,
                cx,
            )
        });
    })
    .unwrap();
    settle(&mut cx, Duration::from_millis(5200));
    shot(&mut cx, window, &out, "03-agent-subagents");
    settle(&mut cx, Duration::from_millis(1500));
    shot(&mut cx, window, &out, "04-agent-question");

    // Claude in a chat (a stand-in that replays Claude Code's stream-json, see tests/fixtures/fake_claude.rs).
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.new_agent(true, window, cx))).unwrap();
    settle(&mut cx, Duration::from_millis(1500));
    let chat = cx.update(|cx| workspace.read(cx).active_chat()).expect("chat");
    shot(&mut cx, window, &out, "05-chat-empty");
    cx.update(|cx| chat.update(cx, |chat, cx| chat.send("Bonjour, explique-moi ce projet", cx)));
    settle(&mut cx, Duration::from_millis(2000));
    cx.update(|cx| chat.update(cx, |chat, cx| chat.send("Cherche le bug", cx)));
    settle(&mut cx, Duration::from_millis(2500));
    shot(&mut cx, window, &out, "06-chat-tools");
    cx.update(|cx| chat.update(cx, |chat, cx| chat.send("Lance les tests", cx)));
    settle(&mut cx, Duration::from_millis(2000));
    shot(&mut cx, window, &out, "07-chat-permission");
    cx.update(|cx| chat.update(cx, |chat, cx| chat.answer_first(true, cx)));
    settle(&mut cx, Duration::from_millis(1500));
    shot(&mut cx, window, &out, "08-chat-allowed");

    // Rich mentions: what `@` offers, what `@terminal:` lists, then a terminal's text joined to a message.
    let compose = |cx: &mut HeadlessAppContext, text: &str| {
        cx.update_window(window, |_, window, cx| chat.update(cx, |chat, cx| chat.set_composer(text, window, cx)))
            .unwrap();
    };
    compose(&mut cx, "Regarde @");
    settle(&mut cx, Duration::from_millis(300));
    shot(&mut cx, window, &out, "08b-chat-mentions");
    compose(&mut cx, "Regarde @terminal:");
    settle(&mut cx, Duration::from_millis(300));
    shot(&mut cx, window, &out, "08c-chat-mention-terminal");
    compose(&mut cx, "");
    cx.update(|cx| chat.update(cx, |chat, cx| chat.send("Que dit @terminal ?", cx)));
    settle(&mut cx, Duration::from_millis(2000));
    shot(&mut cx, window, &out, "08d-chat-mention-sent");

    // The home screen: a second chat waiting on a permission, the first one done.
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.new_agent(true, window, cx))).unwrap();
    settle(&mut cx, Duration::from_millis(1000));
    let second = cx.update(|cx| workspace.read(cx).active_chat()).expect("chat");
    cx.update(|cx| second.update(cx, |chat, cx| chat.send("Lance les tests", cx)));
    settle(&mut cx, Duration::from_millis(2500));
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_home(window, cx))).unwrap();
    settle(&mut cx, Duration::from_millis(800));
    shot(&mut cx, window, &out, "21-home");
    cx.update(|cx| second.update(cx, |chat, cx| chat.answer_first(false, cx)));
    settle(&mut cx, Duration::from_millis(1000));

    // The review, full screen, with a comment on a line.
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_review(window, cx))).unwrap();
    settle(&mut cx, Duration::from_millis(2500));
    if let Some(diff) = cx.update(|cx| workspace.read(cx).review_diff()) {
        cx.update_window(window, |_, window, cx| {
            diff.update(cx, |d, cx| {
                d.comment_line(10, "Garde le max(0.0) mais explique pourquoi en commentaire.", window, cx)
            })
        })
        .unwrap();
    }
    settle(&mut cx, Duration::from_millis(800));
    shot(&mut cx, window, &out, "22-review");
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_home(window, cx))).unwrap();

    // Git: the panel on this repository, then a diff.
    cx.update(|cx| workspace.update(cx, |ws, cx| ws.set_right_panel(true, cx)));
    settle(&mut cx, Duration::from_millis(2500));
    shot(&mut cx, window, &out, "09-git-panel");
    if let Some(panel) = cx.update(|cx| workspace.read(cx).active_git_panel()) {
        cx.update(|cx| panel.update(cx, |panel, cx| panel.open_first_change(cx)));
        settle(&mut cx, Duration::from_millis(1500));
        shot(&mut cx, window, &out, "10-git-diff");
    }

    // Files: the explorer, an editor, a Markdown preview, the file search.
    cx.update(|cx| workspace.update(cx, |ws, cx| ws.show_files(cx)));
    settle(&mut cx, Duration::from_millis(800));
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |ws, cx| ws.open_project_file("src/app/layout.rs", window, cx))
    })
    .unwrap();
    settle(&mut cx, Duration::from_millis(2500));
    shot(&mut cx, window, &out, "13-editor");
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |ws, cx| ws.open_project_file("README.md", window, cx))
    })
    .unwrap();
    settle(&mut cx, Duration::from_millis(1500));
    if let Some(editor) = cx.update(|cx| workspace.read(cx).active_editor()) {
        cx.update(|cx| editor.update(cx, |e, cx| e.toggle_preview(cx)));
    }
    settle(&mut cx, Duration::from_millis(1500));
    shot(&mut cx, window, &out, "14-markdown-preview");
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.find_file(window, cx))).unwrap();
    settle(&mut cx, Duration::from_millis(2500));
    shot(&mut cx, window, &out, "15-file-search");
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.find_file(window, cx))).unwrap();
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_palette("", window, cx))).unwrap();
    settle(&mut cx, Duration::from_millis(800));
    shot(&mut cx, window, &out, "15b-palette");
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_palette("lay", window, cx)))
        .unwrap();
    settle(&mut cx, Duration::from_millis(1200));
    shot(&mut cx, window, &out, "15c-palette-query");
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_palette("", window, cx))).unwrap();
    cx.update(|cx| workspace.update(cx, |ws, cx| ws.set_right_panel(true, cx)));

    // The pages over the tabs.
    cx.update(|cx| workspace.update(cx, |ws, cx| ws.set_right_panel(false, cx)));
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_page(true, window, cx))).unwrap();
    settle(&mut cx, Duration::from_millis(2000));
    shot(&mut cx, window, &out, "16-skills");
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_page(false, window, cx))).unwrap();
    settle(&mut cx, Duration::from_millis(4000));
    shot(&mut cx, window, &out, "17-docker");
    // The scheduled tasks: none yet, the morning review's form, then a list.
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_schedules(false, window, cx)))
        .unwrap();
    settle(&mut cx, Duration::from_millis(500));
    shot(&mut cx, window, &out, "17b-schedules-empty");
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_schedules(true, window, cx)))
        .unwrap();
    settle(&mut cx, Duration::from_millis(500));
    shot(&mut cx, window, &out, "17c-schedules-form");
    let saved_at = jiff::ZonedDateTime::now().datetime();
    cx.update(|cx| {
        workspace.update(cx, |ws, _| {
            ws.add_schedule(
                "Point sur le projet",
                "Fais le point sur le projet : ce qui a changé, l'état des tests.",
                "08:30",
                saved_at,
            );
            ws.add_schedule("Suite de tests", "Lance toute la suite de tests et résume les échecs.", "18:00", saved_at);
        })
    });
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.show_schedules(false, window, cx)))
        .unwrap();
    settle(&mut cx, Duration::from_millis(500));
    shot(&mut cx, window, &out, "17d-schedules");
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.ask_delete_schedule(window, cx)))
        .unwrap();
    settle(&mut cx, Duration::from_millis(300));
    shot(&mut cx, window, &out, "17e-schedules-delete");
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.cancel_delete_schedule(window, cx)))
        .unwrap();
    cx.update(|cx| workspace.update(cx, |ws, cx| ws.show_settings(true, cx)));
    settle(&mut cx, Duration::from_millis(500));
    shot(&mut cx, window, &out, "18-settings");

    // The other themes: the Paramètres page, then the window behind it.
    for id in ["clair", "abysses", "graphite"] {
        cx.update(|cx| theme::set(id, cx));
        settle(&mut cx, Duration::from_millis(300));
        shot(&mut cx, window, &out, &format!("19-settings-{id}"));
    }
    cx.update(|cx| workspace.update(cx, |ws, cx| ws.show_settings(false, cx)));
    cx.update(|cx| workspace.update(cx, |ws, cx| ws.set_right_panel(true, cx)));
    for id in ["clair", "abysses", "graphite"] {
        cx.update(|cx| theme::set(id, cx));
        settle(&mut cx, Duration::from_millis(300));
        shot(&mut cx, window, &out, &format!("20-theme-{id}"));
    }
    cx.update(|cx| theme::set(theme::THEMES[0].id, cx));

    // A merge stopped on a conflict, in a throwaway repository.
    let repo = std::env::temp_dir().join(format!("capitaine-conflit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&repo);
    std::fs::create_dir_all(&repo).unwrap();
    let r = repo.to_string_lossy().into_owned();
    let sh = |args: &[&str]| {
        std::process::Command::new("git").args(args).current_dir(&repo).output().unwrap();
    };
    sh(&["init", "-q", "-b", "main"]);
    sh(&["config", "user.email", "demo@example.com"]);
    sh(&["config", "user.name", "Demo"]);
    std::fs::write(repo.join("config.toml"), "[server]\nport = 8080\nhost = \"localhost\"\n").unwrap();
    sh(&["add", "."]);
    sh(&["commit", "-qm", "init"]);
    sh(&["switch", "-qc", "feat/port"]);
    std::fs::write(repo.join("config.toml"), "[server]\nport = 9090\nhost = \"localhost\"\n").unwrap();
    sh(&["commit", "-qam", "port 9090"]);
    sh(&["switch", "-q", "main"]);
    std::fs::write(repo.join("config.toml"), "[server]\nport = 3000\nhost = \"localhost\"\n").unwrap();
    std::fs::write(repo.join("README.md"), "# Démo\n").unwrap();
    sh(&["add", "."]);
    sh(&["commit", "-qm", "port 3000"]);
    sh(&["merge", "feat/port"]);
    std::fs::write(repo.join("notes.txt"), "à faire\n").unwrap();
    let _ = r;
    cx.update_window(window, |_, window, cx| workspace.update(cx, |ws, cx| ws.add_project_path(&repo, window, cx)))
        .unwrap();
    settle(&mut cx, Duration::from_millis(2500));
    shot(&mut cx, window, &out, "11-git-conflict");
    if let Some(panel) = cx.update(|cx| workspace.read(cx).active_git_panel()) {
        cx.update(|cx| panel.update(cx, |panel, cx| panel.open_first_change(cx)));
        settle(&mut cx, Duration::from_millis(1500));
        shot(&mut cx, window, &out, "12-git-conflict-diff");
    }

    // The quota's detail, priced at API rates (CAPITAINE_USAGE_FIXTURE for the percentages).
    cx.update(|cx| workspace.update(cx, |ws, cx| ws.show_usage(cx)));
    settle(&mut cx, Duration::from_millis(2500));
    shot(&mut cx, window, &out, "23-usage");
    cx.update(|cx| cx.quit());
}
