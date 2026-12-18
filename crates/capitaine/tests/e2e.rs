//! End-to-end test, headless: the app runs on a scratch git repository, with stand-ins for Claude
//! (tests/fixtures), through the critical paths, driven the way the interface does it:
//!
//! 1. agents in terminals: a shell, a split, an agent's status, a notification's click
//! 2. Claude in a chat: an answer, an image, a permission, the search, the agent in the sidebar;
//!    then an ACP agent (Gemini) in a chat: an answer, its modes, a permission, a restart
//! 3. files and Git: a file at a line with its blame, the changes, a merge and its follow-up
//! 4. the session: what was open comes back after a restart, layout included
//!
//! `cargo test --features headless` runs it with the unit tests; it fails when one check does.
//! `E2E_SHOTS=<dossier>` also saves screenshots of the main steps. Needs git. Nothing outside
//! temporary folders is touched.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agents::status::AgentState;
use capitaine::workspace::Workspace;
use gpui_kit::*;
use store::layout::SplitDirection;
use ui::{icons, theme};

const STEP: Duration = Duration::from_millis(50);

struct Run {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    shots: Option<PathBuf>,
    results: Vec<(String, Result<(), String>)>,
}

impl Run {
    /// Lets the shells and Claude stand-ins (real processes) work, while the executor runs what they woke.
    fn settle(&mut self, real: Duration) {
        let mut waited = Duration::ZERO;
        while waited < real {
            std::thread::sleep(STEP);
            waited += STEP;
            self.cx.advance_clock(STEP);
            self.cx.run_until_parked();
        }
    }

    /// Waits until `done` holds, at most `max`.
    fn wait(&mut self, max: Duration, mut done: impl FnMut(&mut HeadlessAppContext) -> bool) -> bool {
        let start = Instant::now();
        loop {
            if done(&mut self.cx) {
                return true;
            }
            if start.elapsed() > max {
                return false;
            }
            self.settle(STEP * 2);
        }
    }

    fn ws<R>(&mut self, f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R) -> R {
        let workspace = self.workspace.clone();
        self.cx
            .update_window(self.window, |_, window, cx| workspace.update(cx, |ws, cx| f(ws, window, cx)))
            .expect("fenêtre")
    }

    fn read<R>(&mut self, f: impl FnOnce(&Workspace, &App) -> R) -> R {
        let workspace = self.workspace.clone();
        self.cx.update(|cx| f(workspace.read(cx), cx))
    }

    fn check(&mut self, name: &str, result: Result<(), String>) {
        match &result {
            Ok(()) => println!("ok    {name}"),
            Err(why) => println!("ÉCHEC {name} : {why}"),
        }
        self.results.push((name.to_string(), result));
    }

    /// Types keys as the keyboard would, one after the other ("l s space tab enter").
    fn press(&mut self, keys: &'static str) {
        for key in keys.split(' ') {
            let keystroke = Keystroke::parse(key).unwrap_or_else(|_| panic!("touche inconnue : {key}"));
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                })
                .expect("fenêtre");
            self.settle(STEP);
        }
    }

    /// A wheel turn at the middle of the main area (positive: towards the top).
    fn wheel(&mut self, dy: Pixels) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                let size = window.viewport_size();
                let position = point(size.width * 0.4, size.height * 0.5);
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position,
                        delta: ScrollDelta::Pixels(point(px(0.), dy)),
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .expect("fenêtre");
        self.settle(STEP * 4);
    }

    fn shot(&mut self, name: &str) {
        let Some(dir) = self.shots.clone() else { return };
        self.cx.update_window(self.window, |_, window, _| window.refresh()).ok();
        self.cx.run_until_parked();
        if let Ok(image) = self.cx.capture_screenshot(self.window) {
            let _ = image.save(dir.join(format!("{name}.png")));
        }
    }
}

/// The screen's text without its colors (zsh bolds the `/` it completes).
fn plain(screen: &str) -> String {
    let mut text = String::new();
    let mut chars = screen.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI: ESC [ parameters… final letter.
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            text.push(c);
        }
    }
    text
}

fn ensure(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

fn git(repo: &Path, args: &[&str]) {
    let out = std::process::Command::new("git").args(args).current_dir(repo).output().expect("git");
    assert!(out.status.success(), "git {args:?} : {}", String::from_utf8_lossy(&out.stderr));
}

/// A repository with a commit on main, a branch with one more, a modified file and a new one.
fn scratch_repo(base: &Path) -> PathBuf {
    let repo = base.join("depot");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.email", "e2e@capitaine.dev"]);
    git(&repo, &["config", "user.name", "Capitaine E2E"]);
    std::fs::write(repo.join("README.md"), "# Dépôt\n\nDeuxième ligne\nTroisième ligne\n").unwrap();
    std::fs::write(repo.join("notes.md"), "Des notes\n").unwrap();
    std::fs::write(repo.join("src/a.rs"), "fn a() {}\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "init"]);
    git(&repo, &["switch", "-qc", "feat/x"]);
    std::fs::write(repo.join("src/b.rs"), "fn b() {}\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "ajoute b"]);
    git(&repo, &["switch", "-q", "main"]);
    std::fs::write(repo.join("src/a.rs"), "fn a() { todo!() }\n").unwrap();
    std::fs::write(repo.join("nouveau.txt"), "pas encore suivi\n").unwrap();
    repo
}

fn tiny_png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 120, 40, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).expect("PNG");
    bytes.into_inner()
}

fn open_workspace(cx: &mut HeadlessAppContext) -> (AnyWindowHandle, Entity<Workspace>) {
    let mut workspace = None;
    let window = cx
        .open_window(size(px(1400.), px(900.)), |window, cx| {
            theme::install(window, cx);
            let view = cx.new(|cx| Workspace::new(window, cx));
            workspace = Some(view.clone());
            cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
        })
        .expect("fenêtre");
    (window.into(), workspace.expect("workspace"))
}

fn main() {
    let shots = std::env::var_os("E2E_SHOTS").map(PathBuf::from);
    if let Some(dir) = &shots {
        std::fs::create_dir_all(dir).unwrap();
    }
    let base = std::env::temp_dir().join(format!("capitaine-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("donnees");
    let claude_config = base.join("claude");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&claude_config).unwrap();
    let repo = scratch_repo(&base);
    std::fs::write(
        data.join("projects.json"),
        serde_json::json!({"version": 1, "projects": [{"id": "p1", "name": "depot", "path": repo, "createdAt": 1}]})
            .to_string(),
    )
    .unwrap();
    // SAFETY: set before the app starts any thread.
    unsafe {
        std::env::set_var("CAPITAINE_DATA_DIR", &data);
        std::env::set_var("CLAUDE_CONFIG_DIR", &claude_config);
        std::env::set_var("CAPITAINE_CLAUDE_BIN", env!("CARGO_BIN_EXE_fake-claude"));
        std::env::set_var("CAPITAINE_GEMINI_BIN", env!("CARGO_BIN_EXE_fake-acp"));
        std::env::set_var("FAKE_CLAUDE_SLOW_MS", "300");
    }

    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(
        text_system,
        Arc::new(icons::Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.allow_parking();
    cx.update(capitaine::init);
    let (window, workspace) = open_workspace(&mut cx);
    let mut run = Run { cx, window, workspace, shots, results: Vec::new() };
    run.settle(Duration::from_millis(500));
    let workspace = run.workspace.clone();

    // ---- 1. Agents in terminals -------------------------------------------------------------------
    println!("1. Agents en terminal");
    run.ws(|ws, window, cx| ws.open_tab(Some("echo capitaine-e2e-$((40+2))".into()), window, cx));
    let terminal = run.read(|ws, _| ws.active_terminal()).expect("terminal");
    let ok = run.wait(Duration::from_secs(10), |cx| {
        cx.update(|cx| terminal.update(cx, |t, _| t.snapshot())).contains("capitaine-e2e-42")
    });
    run.check("un terminal lance le shell et affiche sa sortie", ensure(ok, || "la commande n’a rien affiché".into()));

    // Tab completes in the shell instead of moving the focus to a button.
    run.ws(|_, window, cx| terminal.update(cx, |t, cx| t.focus(window, cx)));
    run.settle(Duration::from_millis(200));
    run.press("l s space s r tab");
    let ok = run.wait(Duration::from_secs(5), |cx| {
        plain(&cx.update(|cx| terminal.update(cx, |t, _| t.snapshot()))).contains("ls src/")
    });
    let screen = plain(&run.cx.update(|cx| terminal.update(cx, |t, _| t.snapshot())));
    run.press("ctrl-u");
    run.check(
        "Tab complète le chemin dans le terminal",
        ensure(ok, || {
            format!(
                "« ls sr » + Tab n’a pas donné « ls src/ » : {:?}",
                screen.lines().rev().take(3).collect::<Vec<_>>()
            )
        }),
    );

    // The wheel scrolls back through the output.
    run.ws(|_, window, cx| terminal.update(cx, |t, cx| t.focus(window, cx)));
    run.press("s e q space 3 0 0 enter");
    run.wait(Duration::from_secs(5), |cx| {
        plain(&cx.update(|cx| terminal.update(cx, |t, _| t.snapshot()))).contains("300")
    });
    run.settle(Duration::from_millis(300));
    let offset = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| terminal.read(cx).session().map(|s| s.term.lock().grid().display_offset()))
    };
    run.wheel(px(240.));
    let scrolled = offset(&mut run.cx);
    run.check(
        "la molette remonte dans l’historique du terminal",
        ensure(scrolled.unwrap_or(0) > 0, || format!("décalage : {scrolled:?}")),
    );

    run.ws(|ws, window, cx| ws.split_active(SplitDirection::Row, Some("exit".into()), window, cx));
    let split = run.read(|ws, _| ws.tab_pane_count());
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| workspace.read(cx).tab_pane_count()) == 1);
    run.check(
        "une division s’ouvre, et se ferme quand son shell sort",
        ensure(split == 2 && ok, || format!("{split} panneau(x) après la division, puis pas de fermeture")),
    );

    let first_pane = run.read(|ws, _| ws.active_pane_id()).expect("panneau");
    let fake_agent = format!("FAKE_AGENT_STEP_MS=400 FAKE_AGENT_HOLD_MS=400 '{}'", env!("CARGO_BIN_EXE_fake-agent"));
    run.ws(|ws, window, cx| ws.split_active(SplitDirection::Row, Some(fake_agent), window, cx));
    let working = run.wait(Duration::from_secs(10), |cx| {
        cx.update(|cx| workspace.read(cx).agent_states().contains(&AgentState::Working))
    });
    let blocked = run.wait(Duration::from_secs(10), |cx| {
        cx.update(|cx| workspace.read(cx).agent_states().contains(&AgentState::Blocked))
    });
    run.shot("1-agent");
    run.check(
        "le statut d’un agent (OSC 7501) passe au travail puis en attente",
        ensure(working && blocked, || format!("au travail : {working}, en attente : {blocked}")),
    );
    run.ws(|ws, _, _| ws.notification_clicked(&first_pane));
    let ok = run.wait(Duration::from_secs(3), |cx| {
        cx.update(|cx| workspace.read(cx).active_pane_id()).as_deref() == Some(first_pane.as_str())
    });
    run.check(
        "un clic sur une notification amène à l’agent concerné",
        ensure(ok, || "le panneau n’a pas pris le focus".into()),
    );
    let ok = run.wait(Duration::from_secs(15), |cx| {
        cx.update(|cx| {
            workspace.read(cx).agent_states().iter().all(|s| !matches!(s, AgentState::Working | AgentState::Blocked))
        })
    });
    run.check("l’agent finit et rend la main", ensure(ok, || "l’agent travaille encore".into()));
    run.ws(|ws, window, cx| ws.show_page(true, window, cx));
    let opened = run.read(|ws, _| ws.page_open());
    run.ws(|ws, window, cx| ws.click_agent(&first_pane, window, cx));
    let closed = !run.read(|ws, _| ws.page_open());
    run.check(
        "un clic sur un agent referme la page Skills et agents",
        ensure(opened && closed, || format!("page ouverte : {opened}, refermée : {closed}")),
    );

    // ---- 2. Claude in a chat ----------------------------------------------------------------------
    println!("2. Claude en chat");
    run.ws(|ws, window, cx| ws.new_agent(true, window, cx));
    run.settle(Duration::from_millis(300));
    let chat = run.read(|ws, _| ws.active_chat()).expect("chat");
    let chat_pane = run.read(|ws, _| ws.active_pane_id()).expect("panneau du chat");
    let transcript =
        |cx: &mut HeadlessAppContext, chat: &Entity<chat::ChatView>| cx.update(|cx| chat.read(cx).transcript());
    run.cx.update(|cx| chat.update(cx, |c, cx| c.send("Bonjour", cx)));
    let ok = run.wait(Duration::from_secs(15), |cx| transcript(cx, &chat).contains("Réponse à : Bonjour"));
    let text = transcript(&mut run.cx, &chat);
    run.check("le chat envoie un message et affiche la réponse", ensure(ok, || format!("fil : {text:?}")));

    let attachment = chat::images::from_bytes(ImageFormat::Png, tiny_png()).expect("image");
    run.cx.update(|cx| chat.update(cx, |c, cx| c.attach_images(vec![attachment], cx)));
    run.ws(|_, window, cx| chat.update(cx, |c, cx| c.insert("Voici une capture", window, cx)));
    run.cx.update_window(run.window, |_, window, cx| chat.update(cx, |c, cx| c.submit_composer(window, cx))).unwrap();
    let ok = run.wait(Duration::from_secs(15), |cx| transcript(cx, &chat).contains("Réponse à : Voici une capture"));
    let images = run.cx.update(|cx| chat.read(cx).sent_images());
    run.check(
        "une image jointe part avec le message",
        ensure(ok && images.last() == Some(&1), || format!("réponse : {ok}, images par message : {images:?}")),
    );

    run.cx.update(|cx| chat.update(cx, |c, cx| c.send("Que dit @terminal ?", cx)));
    let ok = run.wait(Duration::from_secs(15), |cx| transcript(cx, &chat).contains("Réponse à : <capitaine-context>"));
    let text = transcript(&mut run.cx, &chat);
    let joined =
        text.contains("<mention name=\"@terminal\">\nTerminal « ") && text.contains("Joint au message : @terminal");
    let hidden = text.lines().any(|l| l == "> Que dit @terminal ?");
    run.check(
        "@terminal joint au message ce qu’affiche un terminal du projet, sans l’afficher dans le fil",
        ensure(ok && joined && hidden, || format!("fil : {text:?}")),
    );

    // The suggestions under the keyboard: ↓ ↑ move, Tab takes, Échap closes.
    let compose = |run: &mut Run, text: &'static str| {
        run.ws(|_, window, cx| {
            chat.update(cx, |c, cx| {
                c.set_composer(text, window, cx);
                c.focus(window, cx);
            })
        });
        run.settle(Duration::from_millis(100));
    };
    let composer = |run: &mut Run| run.cx.update(|cx| chat.read(cx).composer_text(cx));
    compose(&mut run, "Regarde @");
    run.press("down down down up tab");
    let picked = composer(&mut run);
    compose(&mut run, "Regarde @");
    run.press("up tab");
    let last = composer(&mut run);
    compose(&mut run, "Regarde @terminal:");
    run.press("tab");
    let terminal = composer(&mut run);
    compose(&mut run, "Regarde @");
    run.press("escape");
    let closed = run.cx.update(|cx| chat.update(cx, |c, cx| c.suggestion_count(cx)));
    compose(&mut run, "");
    run.check(
        "↓ ↑ choisissent une mention, Tab la complète, Échap ferme la liste",
        ensure(
            picked == "Regarde @commit "
                && last.starts_with("Regarde @")
                && last != "Regarde @"
                && terminal.starts_with("Regarde @terminal:")
                && terminal.ends_with(' ')
                && terminal.len() > "Regarde @terminal: ".len()
                && closed == 0,
            || {
                format!(
                    "↓↓↓↑ Tab : {picked:?}, ↑ Tab : {last:?}, @terminal: Tab : {terminal:?}, après Échap : {closed}"
                )
            },
        ),
    );

    run.cx.update(|cx| chat.update(cx, |c, cx| c.send("Lance les tests", cx)));
    let asked = run.wait(Duration::from_secs(15), |cx| cx.update(|cx| chat.read(cx).pending_permissions()) == 1);
    run.shot("2-chat-permission");
    let listed = run.ws(|ws, _, cx| ws.home_agent_counts(cx));
    run.check(
        "l’accueil range le chat qui demande une permission dans « T’attendent »",
        ensure(listed.0 >= 1, || format!("attendent, à relire, en cours : {listed:?}")),
    );
    let answered = run.ws(|ws, _, cx| ws.answer_waiting_from_home(true, cx));
    let done = run.wait(Duration::from_secs(15), |cx| transcript(cx, &chat).contains("42 tests"));
    run.check(
        "une demande de permission s’affiche, et l’accord donné depuis l’accueil fait continuer Claude",
        ensure(asked && answered && done, || format!("demande : {asked}, réponse : {answered}, suite : {done}")),
    );

    run.cx.update_window(run.window, |_, window, cx| chat.update(cx, |c, cx| c.search("tests", window, cx))).unwrap();
    let ok = run.wait(Duration::from_secs(5), |cx| cx.update(|cx| chat.read(cx).search_matches()) >= 2);
    let found = run.cx.update(|cx| chat.read(cx).search_matches());
    run.check("Ctrl+F trouve le texte dans la conversation", ensure(ok, || format!("{found} résultat(s)")));

    let ok = run.wait(Duration::from_secs(5), |cx| {
        cx.update(|cx| workspace.read(cx).agent_states().contains(&AgentState::Idle))
    });
    let states = run.read(|ws, _| ws.agent_states());
    run.check("un chat au repos reste dans la barre latérale", ensure(ok, || format!("agents listés : {states:?}")));
    run.ws(|ws, window, cx| ws.rename_for_test(&chat_pane, false, "Revue du parseur", window, cx));
    let from_sidebar = run.read(|ws, _| ws.pane_label(&chat_pane));
    run.ws(|ws, window, cx| ws.rename_for_test(&chat_pane, true, "Tests du parseur", window, cx));
    let from_tab = run.read(|ws, _| ws.pane_label(&chat_pane));
    run.check(
        "un agent se renomme depuis la barre latérale, et son onglet suit (et inversement)",
        ensure(
            from_sidebar.as_deref() == Some("Revue du parseur") && from_tab.as_deref() == Some("Tests du parseur"),
            || format!("barre latérale : {from_sidebar:?}, onglet : {from_tab:?}"),
        ),
    );

    // The search over everything finds the agent by its name.
    run.ws(|ws, window, cx| ws.show_palette("parseur", window, cx));
    run.settle(Duration::from_millis(200));
    let labels = run.read(|ws, cx| ws.palette_labels(cx));
    run.ws(|ws, window, cx| ws.show_palette("", window, cx));
    run.check(
        "Ctrl K retrouve un agent par son nom",
        ensure(labels.first().map(String::as_str) == Some("Tests du parseur"), || format!("trouvés : {labels:?}")),
    );

    // An agent started from the home screen in an isolated copy of the repository.
    run.ws(|ws, window, cx| ws.start_from_home("Bonjour depuis une copie", true, window, cx));
    let ok = run.wait(Duration::from_secs(15), |cx| {
        cx.update(|cx| workspace.read(cx).active_chat_cwd(cx)).is_some_and(|cwd| cwd.contains("worktrees"))
    });
    let cwd = run.read(|ws, cx| ws.active_chat_cwd(cx)).unwrap_or_default();
    let copy = std::path::Path::new(&cwd);
    let branch = std::process::Command::new("git")
        .args(["-C", &cwd, "branch", "--show-current"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    run.check(
        "l’accueil lance un agent dans une copie isolée, sur sa propre branche",
        ensure(ok && copy.join("README.md").exists() && branch.starts_with("capitaine/"), || {
            format!("dossier : {cwd:?}, branche : {branch:?}")
        }),
    );
    let isolated = run.read(|ws, _| ws.active_chat()).expect("chat isolé");
    let ok = run
        .wait(Duration::from_secs(15), |cx| transcript(cx, &isolated).contains("Réponse à : Bonjour depuis une copie"));
    let text = transcript(&mut run.cx, &isolated);
    run.check("le chat de la copie isolée reçoit sa tâche", ensure(ok, || format!("fil : {text:?}")));
    run.ws(|ws, window, cx| ws.close_active_pane(window, cx));
    let _ = std::process::Command::new("git")
        .args(["-C", &repo.to_string_lossy(), "worktree", "remove", "--force", &cwd])
        .output();

    // A scheduled task whose time has come starts its agent in the background, once.
    let page_before = run.read(|ws, _| (ws.page_open(), ws.active_pane_id()));
    let today = jiff::ZonedDateTime::now().date();
    let at = |h, m| today.to_datetime(jiff::civil::Time::new(h, m, 0, 0).expect("heure"));
    let yesterday = today.yesterday().expect("hier").to_datetime(jiff::civil::Time::new(23, 0, 0, 0).expect("23:00"));
    run.ws(|ws, _, _| ws.add_schedule("Revue du matin", "Fais le point du matin", "08:30", yesterday));
    let before_time = at(8, 29);
    run.ws(|ws, window, cx| ws.run_schedules_at(before_time, window, cx));
    let early = run.read(|ws, _| ws.chats_named("Revue du matin").len());
    run.check("une tâche planifiée ne part pas avant son heure", ensure(early == 0, || format!("{early} agent(s)")));
    let at_time = at(8, 30);
    run.ws(|ws, window, cx| ws.run_schedules_at(at_time, window, cx));
    let started = run.read(|ws, _| ws.chats_named("Revue du matin"));
    let ok = started.len() == 1
        && run.wait(Duration::from_secs(15), |cx| {
            transcript(cx, &started[0]).contains("Réponse à : Fais le point du matin")
        });
    let text = started.first().map(|c| transcript(&mut run.cx, c)).unwrap_or_default();
    run.check(
        "une tâche planifiée lance son agent à l’heure dite, avec sa consigne",
        ensure(ok, || format!("{} agent(s), fil : {text:?}", started.len())),
    );
    let page_after = run.read(|ws, _| (ws.page_open(), ws.active_pane_id()));
    run.check(
        "l’agent planifié part en arrière-plan, sans changer l’onglet affiché",
        ensure(page_before == page_after, || format!("avant : {page_before:?}, après : {page_after:?}")),
    );
    let later = at(17, 0);
    run.ws(|ws, window, cx| ws.run_schedules_at(later, window, cx));
    let count = run.read(|ws, _| ws.chats_named("Revue du matin").len());
    run.check("une tâche planifiée ne part qu’une fois par jour", ensure(count == 1, || format!("{count} agents")));
    run.shot("tache-planifiee");
    run.ws(|ws, window, cx| ws.close_panes_named("Revue du matin", window, cx));

    // ---- 2b. An ACP agent in a chat ----------------------------------------------------------------
    println!("2b. Gemini en chat (ACP)");
    store::settings::AgentSettings::update(|s| s.agent = store::session::AgentKind::Gemini);
    run.ws(|ws, window, cx| ws.new_agent(true, window, cx));
    store::settings::AgentSettings::update(|s| s.agent = Default::default());
    run.settle(Duration::from_millis(300));
    let gemini = run.read(|ws, _| ws.active_chat()).expect("chat Gemini");
    run.cx.update(|cx| gemini.update(cx, |c, cx| c.send("Bonjour Gemini", cx)));
    let ok = run.wait(Duration::from_secs(15), |cx| transcript(cx, &gemini).contains("Réponse à : Bonjour Gemini"));
    let text = transcript(&mut run.cx, &gemini);
    let name = run.cx.update(|cx| gemini.read(cx).agent_name());
    run.check(
        "un chat Gemini (ACP) envoie un message et affiche la réponse et le plan",
        ensure(ok && name == "Gemini" && text.contains("[TodoWrite]"), || format!("{name} : {text:?}")),
    );
    let choices = run.cx.update(|cx| gemini.read(cx).acp_choice_names());
    run.cx.update(|cx| gemini.update(cx, |c, cx| c.pick_acp_choice("mode", "yolo", cx)));
    let picked = run.wait(Duration::from_secs(5), |cx| {
        cx.update(|cx| gemini.read(cx).acp_choice_names()) == ["Tout accepter".to_string()]
    });
    run.check(
        "le chat propose les modes de l’agent, et en change",
        ensure(choices == ["Demander".to_string()] && picked, || format!("choix : {choices:?}")),
    );
    run.shot("2b-chat-gemini");

    run.cx.update(|cx| gemini.update(cx, |c, cx| c.send("Lance les tests", cx)));
    let asked = run.wait(Duration::from_secs(15), |cx| cx.update(|cx| gemini.read(cx).pending_permissions()) == 1);
    let answered = run.ws(|ws, _, cx| ws.answer_waiting_from_home(true, cx));
    let done = run.wait(Duration::from_secs(15), |cx| transcript(cx, &gemini).contains("Les 42 tests passent"));
    let text = transcript(&mut run.cx, &gemini);
    run.check(
        "une demande de permission ACP s’affiche, et l’accord donné depuis l’accueil fait continuer l’agent",
        ensure(asked && answered && done && text.contains("[Bash]"), || {
            format!("demande : {asked}, réponse : {answered}, fil : {text:?}")
        }),
    );
    let (app, blocker) = run.cx.update(|cx| {
        let chat = gemini.read(cx);
        (chat.agent_session(None).map(|s| s.app).unwrap_or_default(), chat.switch_blocker())
    });
    run.check(
        "la barre latérale nomme l’agent, et sa conversation reste en chat",
        ensure(app == "gemini" && blocker.is_some(), || format!("app : {app}, bascule : {blocker:?}")),
    );
    // Stopped, then written to again: the agent comes back on the same session, without drawing
    // the conversation read back twice.
    run.cx.update(|cx| gemini.update(cx, |c, _| c.stop()));
    run.cx.update(|cx| gemini.update(cx, |c, cx| c.send("Encore", cx)));
    let ok = run.wait(Duration::from_secs(15), |cx| transcript(cx, &gemini).contains("Réponse à : Encore"));
    let text = transcript(&mut run.cx, &gemini);
    run.check(
        "l’agent relancé reprend sa session sans redessiner l’historique",
        ensure(ok && !text.contains("Réponse d’hier"), || format!("fil : {text:?}")),
    );
    run.ws(|ws, window, cx| ws.close_panes_named("Bonjour Gemini", window, cx));

    // Gemini started in a terminal: it doesn't report its state, so it's found among the terminal's
    // processes, and listed with its mark.
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // The ACP stand-in under Gemini's name: it waits on its input like the real one.
    #[cfg(unix)]
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_fake-acp"), bin.join("gemini")).unwrap();
    run.ws(|ws, window, cx| ws.open_tab(Some(format!("'{}'", bin.join("gemini").display())), window, cx));
    let terminal_pane = run.read(|ws, _| ws.active_pane_id()).expect("terminal Gemini");
    let found = run.wait(Duration::from_secs(15), |cx| {
        cx.update(|cx| workspace.read(cx).agent_apps())
            .iter()
            .any(|(id, app, tracked)| *id == terminal_pane && app == "gemini" && !tracked)
    });
    let apps = run.read(|ws, _| ws.agent_apps());
    run.check(
        "Gemini lancé dans un terminal apparaît dans la barre latérale, avec son logo",
        ensure(found, || format!("agents : {apps:?}")),
    );
    run.shot("2c-terminal-gemini");
    run.ws(|ws, window, cx| ws.close_pane_for_test(&terminal_pane, window, cx));

    // Paramètres › Comptes: each agent, installed or not, signed in or not.
    run.ws(|ws, _, cx| ws.show_accounts(cx));
    let listed = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| workspace.read(cx).account_rows()).is_some());
    let rows = run.read(|ws, _| ws.account_rows()).unwrap_or_default();
    run.shot("2d-comptes");
    run.ws(|ws, _, cx| ws.show_settings(true, cx));
    run.settle(Duration::from_millis(200));
    run.shot("2e-parametres");
    run.ws(|ws, _, cx| ws.show_settings(false, cx));
    let names: Vec<&str> = rows.iter().map(|(n, _)| n.as_str()).collect();
    run.check(
        "l’onglet Comptes liste Claude, Gemini et Codex, et trouve Claude installé",
        ensure(listed && names == ["Claude", "Gemini", "Codex"] && rows[0].1, || format!("comptes : {rows:?}")),
    );

    // ---- 3. Files and Git -------------------------------------------------------------------------
    println!("3. Fichiers et Git");
    run.ws(|ws, window, cx| ws.open_file_at_line("p1", repo.join("README.md"), 3, window, cx));
    let ok = run.wait(Duration::from_secs(5), |cx| {
        cx.update(|cx| workspace.read(cx).active_editor().map(|e| e.read(cx).cursor_line(cx))) == Some(2)
    });
    run.check(
        "un fichier s’ouvre à la ligne demandée (lien du chat)",
        ensure(ok, || "le curseur n’est pas sur la ligne 3".into()),
    );
    let ok = run.wait(Duration::from_secs(10), |cx| {
        cx.update(|cx| workspace.read(cx).active_editor().and_then(|e| e.read(cx).blame_label()))
            .is_some_and(|l| l.starts_with("Toi"))
    });
    let label = run.read(|ws, cx| ws.active_editor().and_then(|e| e.read(cx).blame_label()));
    run.check("le blame dit qui a modifié la ligne du curseur", ensure(ok, || format!("blame : {label:?}")));

    run.ws(|ws, _, cx| ws.set_right_panel(true, cx));
    run.settle(Duration::from_millis(300));
    let panel = run.read(|ws, _| ws.active_git_panel()).expect("panneau Git");
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| workspace.read(cx).git_change_count()) == 2);
    let count = run.read(|ws, _| ws.git_change_count());
    run.check("l’onglet Git compte les fichiers modifiés", ensure(ok, || format!("compteur : {count}")));

    // The explorer's search: a few letters, ↓ to the second result, Enter opens it, Escape clears.
    run.ws(|ws, _, cx| ws.show_files(cx));
    run.settle(Duration::from_millis(300));
    let explorer = run.read(|ws, _| ws.active_explorer()).expect("explorateur");
    run.ws(|_, window, cx| explorer.update(cx, |e, cx| e.focus_search(window, cx)));
    run.settle(Duration::from_millis(200));
    run.press("m d");
    run.shot("3-file-search");
    let found = |cx: &mut HeadlessAppContext| cx.update(|cx| explorer.read(cx).search_results());
    let ok = run.wait(Duration::from_secs(5), |cx| found(cx).1.len() == 2);
    let (query, results) = found(&mut run.cx);
    run.check(
        "la recherche de l’explorateur trouve les fichiers",
        ensure(ok && query == "md", || format!("« {query} » : {results:?}")),
    );
    run.press("down enter");
    let second = repo.join(results.get(1).cloned().unwrap_or_default());
    let ok = run.wait(Duration::from_secs(5), |cx| {
        cx.update(|cx| workspace.read(cx).active_editor().map(|e| e.read(cx).path.clone())) == Some(second.clone())
    });
    let opened = run.read(|ws, cx| ws.active_editor().map(|e| e.read(cx).path.clone()));
    run.check(
        "↓ puis Entrée ouvrent le deuxième résultat",
        ensure(ok, || format!("attendu {second:?}, ouvert {opened:?}")),
    );
    run.ws(|_, window, cx| explorer.update(cx, |e, cx| e.focus_search(window, cx)));
    run.settle(Duration::from_millis(200));
    run.press("escape");
    let (query, _) = found(&mut run.cx);
    run.check("Échap vide la recherche", ensure(query.is_empty(), || format!("requête restante : « {query} »")));

    // Previews: an image, a CSV file as a table, the pages of a PDF, the drawing of an SVG (outside
    // the repository: they'd count as changes).
    let previews = base.join("apercus");
    std::fs::create_dir_all(&previews).unwrap();
    std::fs::write(previews.join("pixel.png"), tiny_png()).unwrap();
    std::fs::write(previews.join("scores.csv"), "nom;score\nAda;12\nBob;9\n").unwrap();
    std::fs::write(previews.join("doc.pdf"), files::preview::tiny_pdf()).unwrap();
    std::fs::write(
        previews.join("rond.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><circle cx="12" cy="12" r="10" fill="orange"/></svg>"#,
    )
    .unwrap();
    let shown = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| workspace.read(cx).active_editor().map(|e| e.read(cx).shown(cx))).unwrap_or_default()
    };
    for (file, expected, what) in [
        ("pixel.png", "image 2×2", "une image s’affiche dans son onglet"),
        ("scores.csv", "tableau 2×2", "un CSV s’affiche en tableau (séparateur ;)"),
        ("doc.pdf", "pdf 1 page(s), 1 dessinée(s)", "un PDF s’affiche, ses pages dessinées"),
        ("rond.svg", "svg 24×24", "un SVG s’affiche à côté de son texte"),
    ] {
        run.ws(|ws, window, cx| ws.open_path("p1", previews.join(file), window, cx));
        let ok = run.wait(Duration::from_secs(10), |cx| shown(cx) == expected);
        let got = shown(&mut run.cx);
        run.shot(&format!("3-apercu-{file}"));
        run.check(what, ensure(ok, || format!("attendu « {expected} », montré « {got} »")));
    }
    // The zoom of a PDF: + zooms in from the fitted page, Ctrl+0 fits it again.
    run.ws(|ws, window, cx| ws.open_path("p1", previews.join("doc.pdf"), window, cx));
    run.settle(Duration::from_millis(300));
    let zoom = |cx: &mut HeadlessAppContext| {
        cx.update(|cx| workspace.read(cx).active_editor().and_then(|e| e.update(cx, |e, _| e.zoom())))
    };
    let fitted = zoom(&mut run.cx);
    if let Some(editor) = run.read(|ws, _| ws.active_editor()) {
        run.cx.update(|cx| editor.update(cx, |e, cx| e.zoom_step(true, cx)));
        run.settle(Duration::from_millis(300));
        let zoomed = zoom(&mut run.cx);
        run.shot("3-apercu-zoom");
        run.ws(|_, window, cx| editor.update(cx, |e, cx| e.focus(window, cx)));
        run.press("ctrl-0");
        run.settle(Duration::from_millis(300));
        let back = zoom(&mut run.cx);
        run.check(
            "le zoom d’un PDF grandit avec +, et Ctrl+0 l’ajuste à nouveau",
            ensure(
                matches!((fitted, zoomed, back), (Some((a, true)), Some((b, false)), Some((c, true))) if b > a && c == a),
                || format!("ajusté {fitted:?}, zoomé {zoomed:?}, Ctrl+0 {back:?}"),
            ),
        );
    }
    // Ctrl+S on an image writes nothing (the editor holds none of it).
    run.ws(|ws, window, cx| ws.open_path("p1", previews.join("pixel.png"), window, cx));
    if let Some(editor) = run.read(|ws, _| ws.active_editor()) {
        run.cx.update(|cx| editor.update(cx, |e, cx| e.save(cx)));
    }
    let kept = std::fs::read(previews.join("pixel.png")).is_ok_and(|bytes| bytes == tiny_png());
    run.check(
        "enregistrer un onglet d’image ne touche pas au fichier",
        ensure(kept, || "l’image a été réécrite".into()),
    );
    run.ws(|ws, _, cx| ws.set_right_panel(true, cx));

    run.cx.update(|cx| panel.update(cx, |p, cx| p.start_merge("feat/x", "main", cx)));
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| panel.read(cx).merge_preview()).is_some());
    let preview = run.cx.update(|cx| panel.read(cx).merge_preview());
    run.shot("3-git-merge");
    run.check(
        "le merge annonce combien de commits il apporte",
        ensure(ok && matches!(preview, Some(Ok(p)) if p.commits == 1 && p.can_fast_forward), || {
            format!("aperçu : {preview:?}")
        }),
    );
    run.cx.update(|cx| panel.update(cx, |p, cx| p.confirm_merge(cx)));
    let ok = run.wait(Duration::from_secs(15), |cx| cx.update(|cx| panel.read(cx).merged()).is_some());
    let message = run.cx.update(|cx| panel.read(cx).last_message());
    run.check(
        "le merge de feat/x dans main passe et propose la suite",
        ensure(ok, || format!("message : {message:?}")),
    );
    run.settle(Duration::from_millis(500));
    run.cx.update(|cx| panel.update(cx, |p, cx| p.delete_merged_branch(cx)));
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| panel.read(cx).merged()).is_some_and(|m| m.deleted));
    let message = run.cx.update(|cx| panel.read(cx).last_message());
    run.check(
        "la branche mergée se supprime depuis la suite du merge",
        ensure(ok, || format!("message : {message:?}")),
    );

    // The review, full screen: a comment on a line goes to the project's chat.
    run.ws(|ws, window, cx| ws.show_review(window, cx));
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| workspace.read(cx).review_diff()).is_some());
    run.check("la revue Git s’ouvre sur le premier fichier modifié", ensure(ok, || "aucun diff montré".into()));
    if let Some(diff) = run.read(|ws, _| ws.review_diff()) {
        run.ws(|_, window, cx| diff.update(cx, |d, cx| d.comment_line(1, "Renomme cette fonction", window, cx)));
    }
    run.ws(|ws, window, cx| ws.send_review(window, cx));
    let ok = run.wait(Duration::from_secs(15), |cx| transcript(cx, &chat).contains("Renomme cette fonction"));
    let text = transcript(&mut run.cx, &chat);
    run.check(
        "un commentaire de la revue part vers le chat du projet",
        ensure(ok, || format!("fil : {:?}", text.lines().last())),
    );

    // ---- 4. The session ---------------------------------------------------------------------------
    println!("4. Session");
    // Diff tabs aren't kept; the others are.
    let tabs = run.read(|ws, _| ws.tab_ids().len());
    run.ws(|ws, _, cx| ws.save_session(cx));
    // A second window reads the session back, as the next launch would.
    let (window, restored) = open_workspace(&mut run.cx);
    run.window = window;
    run.workspace = restored.clone();
    run.settle(Duration::from_millis(800));
    let back = run.read(|ws, _| ws.tab_ids().len());
    run.check(
        "les onglets reviennent au lancement suivant",
        ensure(back == tabs, || format!("{tabs} onglet(s) enregistrés, {back} revenu(s)")),
    );
    let label = run.read(|ws, _| ws.pane_label(&chat_pane));
    let listed = run.wait(Duration::from_secs(5), |cx| {
        cx.update(|cx| restored.read(cx).agent_states().contains(&AgentState::Idle))
    });
    run.check(
        "le chat revient, avec son nom, dans la barre latérale",
        ensure(label.as_deref() == Some("Tests du parseur") && listed, || format!("nom : {label:?}, listé : {listed}")),
    );
    let layout = run.read(|ws, _| ws.right_panel());
    run.check(
        "la disposition revient (panneau de droite ouvert sur Git)",
        ensure(layout == (true, true), || format!("(ouvert, sur Git) : {layout:?}")),
    );
    run.shot("4-session");

    // ---- Verdict ----------------------------------------------------------------------------------
    let failed = run.results.iter().filter(|(_, r)| r.is_err()).count();
    println!();
    println!("{} vérifications, {failed} échec(s)", run.results.len());
    run.cx.update(|cx| cx.quit());
    let _ = std::fs::remove_dir_all(&base);
    std::process::exit(if failed == 0 { 0 } else { 1 });
}
