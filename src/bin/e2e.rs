//! End-to-end check, headless: the app runs on a scratch git repository with stand-ins for Claude
//! (`scripts/fake-claude-chat.mjs`, `scripts/fake-agent.mjs`), each feature is exercised the way
//! the interface does it, and every check must pass. Exits with 1 when one fails; screenshots of a
//! few steps land in the folder given (optional), to look at what went wrong.
//!
//! `cargo run --bin e2e --features screenshots -- [<dossier de captures>]`
//!
//! Needs git and node. Nothing outside temporary folders is touched (its own data folder, Claude
//! config folder and repositories).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use capitaine::agents::status::AgentState;
use capitaine::app::layout::SplitDirection;
use capitaine::app::workspace::{CloseGroup, Workspace};
use capitaine::ui::{icons, theme};
use gpui_kit::*;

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
        self.cx.update_window(self.window, |_, window, cx| workspace.update(cx, |ws, cx| f(ws, window, cx))).expect("fenêtre")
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

    fn shot(&mut self, name: &str) {
        let Some(dir) = self.shots.clone() else { return };
        self.cx.update_window(self.window, |_, window, _| window.refresh()).ok();
        self.cx.run_until_parked();
        if let Ok(image) = self.cx.capture_screenshot(self.window) {
            let _ = image.save(dir.join(format!("{name}.png")));
        }
    }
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

fn main() {
    let shots = std::env::args().nth(1).map(PathBuf::from);
    if let Some(dir) = &shots {
        std::fs::create_dir_all(dir).unwrap();
    }
    let scripts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").canonicalize().expect("dossier tests/fixtures");
    let base = std::env::temp_dir().join(format!("capitaine-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("donnees");
    let claude_config = base.join("claude");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&claude_config).unwrap();
    let repo = scratch_repo(&base);
    let other = base.join("autre");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(data.join("projects.json"), serde_json::json!({"version": 1, "projects": [{"id": "p1", "name": "depot", "path": repo, "createdAt": 1}]}).to_string()).unwrap();
    let fixture = data.join("update.json");
    std::fs::write(&fixture, r#"{"version": "9.9.9", "notes": ["Une nouveauté"]}"#).unwrap();
    // SAFETY: set before the app starts any thread.
    unsafe {
        std::env::set_var("CAPITAINE_DATA_DIR", &data);
        std::env::set_var("CLAUDE_CONFIG_DIR", &claude_config);
        std::env::set_var("CAPITAINE_CLAUDE_BIN", scripts.join("fake-claude-chat.mjs"));
        std::env::set_var("FAKE_CLAUDE_SLOW_MS", "300");
        std::env::set_var("CAPITAINE_UPDATE_FIXTURE", &fixture);
    }

    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(text_system, Arc::new(icons::Assets), gpui_kit::platform::current_headless_renderer);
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
    let mut run = Run { cx, window: window.into(), workspace: workspace.unwrap(), shots, results: Vec::new() };
    run.settle(Duration::from_millis(500));

    let projects = run.read(|ws, _| ws.project_ids());
    run.check("le projet du fichier projects.json est ouvert", ensure(projects == ["p1"], || format!("projets : {projects:?}")));

    // ---- Terminal ----------------------------------------------------------------------------
    run.ws(|ws, window, cx| ws.open_tab(Some("echo capitaine-e2e-$((40+2))".into()), window, cx));
    let terminal = run.read(|ws, _| ws.active_terminal()).expect("terminal");
    let screen = |cx: &mut HeadlessAppContext, terminal: &Entity<capitaine::terminal::view::TerminalView>| cx.update(|cx| terminal.update(cx, |t, _| t.snapshot()));
    let ok = run.wait(Duration::from_secs(10), |cx| screen(cx, &terminal).contains("capitaine-e2e-42"));
    run.check("un terminal lance le shell et affiche sa sortie", ensure(ok, || "la commande n’a rien affiché".into()));
    run.shot("01-terminal");

    let notes = repo.join("notes.md");
    run.ws(|ws, window, cx| ws.insert_path(&notes, window, cx));
    let ok = run.wait(Duration::from_secs(5), |cx| screen(cx, &terminal).contains("notes.md"));
    run.check("« Insérer le chemin dans le terminal » tape le chemin", ensure(ok, || "le chemin n’apparaît pas dans le terminal".into()));
    // Cleared from the prompt, so the shell stays usable.
    run.cx.update(|cx| terminal.update(cx, |t, _| t.paste("\u{15}")));

    // ---- Splits and agents ---------------------------------------------------------------------
    run.ws(|ws, window, cx| ws.split_active(SplitDirection::Row, Some("exit".into()), window, cx));
    let split = run.read(|ws, _| ws.tab_pane_count());
    let workspace = run.workspace.clone();
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| workspace.read(cx).tab_pane_count()) == 1);
    run.check("une division s’ouvre, et se ferme quand son shell sort", ensure(split == 2 && ok, || format!("{split} panneau(x) après la division, puis pas de fermeture")));

    let first_pane = run.read(|ws, _| ws.active_pane_id()).expect("panneau");
    let fake_agent = format!("FAKE_AGENT_STEP_MS=400 FAKE_AGENT_HOLD_MS=400 node {}", scripts.join("fake-agent.mjs").display());
    run.ws(|ws, window, cx| ws.split_active(SplitDirection::Row, Some(fake_agent), window, cx));
    let working = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| workspace.read(cx).agent_states().contains(&AgentState::Working)));
    let blocked = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| workspace.read(cx).agent_states().contains(&AgentState::Blocked)));
    run.shot("02-agent");
    run.check("le statut d’un agent (OSC 7501) passe au travail puis en attente", ensure(working && blocked, || format!("au travail : {working}, en attente : {blocked}")));

    run.ws(|ws, _, _| ws.notification_clicked(&first_pane));
    let ok = run.wait(Duration::from_secs(3), |cx| cx.update(|cx| workspace.read(cx).active_pane_id()).as_deref() == Some(first_pane.as_str()));
    run.check("un clic sur une notification amène à l’agent concerné", ensure(ok, || "le panneau n’a pas pris le focus".into()));
    let ok = run.wait(Duration::from_secs(15), |cx| cx.update(|cx| workspace.read(cx).agent_states().iter().all(|s| !matches!(s, AgentState::Working | AgentState::Blocked))));
    run.check("l’agent finit et rend la main", ensure(ok, || "l’agent travaille encore".into()));

    // ---- Chat ----------------------------------------------------------------------------------
    run.ws(|ws, window, cx| ws.new_agent(true, window, cx));
    run.settle(Duration::from_millis(300));
    let chat = run.read(|ws, _| ws.active_chat()).expect("chat");
    let transcript = |cx: &mut HeadlessAppContext, chat: &Entity<capitaine::chat::ChatView>| cx.update(|cx| chat.read(cx).transcript());
    run.cx.update(|cx| chat.update(cx, |c, cx| c.send("Bonjour", cx)));
    let ok = run.wait(Duration::from_secs(15), |cx| transcript(cx, &chat).contains("Réponse à : Bonjour"));
    let text = transcript(&mut run.cx, &chat);
    run.check("le chat envoie un message et affiche la réponse", ensure(ok, || format!("fil : {text:?}")));
    let ok = run.wait(Duration::from_secs(5), |cx| cx.update(|cx| workspace.read(cx).agent_states().contains(&AgentState::Idle)));
    let states = run.read(|ws, _| ws.agent_states());
    run.check("un chat au repos reste dans la barre latérale", ensure(ok, || format!("agents listés : {states:?}")));

    let chat_pane = run.read(|ws, _| ws.active_pane_id()).expect("panneau du chat");
    run.ws(|ws, window, cx| ws.rename_for_test(&chat_pane, false, "Revue du parseur", window, cx));
    let from_sidebar = run.read(|ws, _| ws.pane_label(&chat_pane));
    run.ws(|ws, window, cx| ws.rename_for_test(&chat_pane, true, "Tests du parseur", window, cx));
    let from_tab = run.read(|ws, _| ws.pane_label(&chat_pane));
    let tab = run.read(|ws, _| ws.tab_ids().last().and_then(|t| ws.tab_custom_title(t)));
    run.check(
        "un agent se renomme depuis la barre latérale, et son onglet suit (et inversement)",
        ensure(from_sidebar.as_deref() == Some("Revue du parseur") && from_tab.as_deref() == Some("Tests du parseur") && tab.is_none(), || format!("barre latérale : {from_sidebar:?}, onglet : {from_tab:?}, titre propre de l’onglet : {tab:?}")),
    );

    let attachment = capitaine::chat::images::from_bytes(ImageFormat::Png, tiny_png()).expect("image");
    run.cx.update(|cx| {
        chat.update(cx, |c, cx| {
            c.attach(vec![attachment], cx);
        })
    });
    run.ws(|_, window, cx| chat.update(cx, |c, cx| c.insert("Voici une capture", window, cx)));
    run.cx.update_window(run.window, |_, window, cx| chat.update(cx, |c, cx| c.submit(window, cx))).unwrap();
    let ok = run.wait(Duration::from_secs(15), |cx| transcript(cx, &chat).contains("Réponse à : Voici une capture"));
    let images = run.cx.update(|cx| chat.read(cx).sent_images());
    run.check("une image jointe part avec le message", ensure(ok && images.last() == Some(&1), || format!("réponse : {ok}, images par message : {images:?}")));
    run.shot("03-chat-image");

    run.cx.update(|cx| chat.update(cx, |c, cx| c.send("Lance les tests", cx)));
    let asked = run.wait(Duration::from_secs(15), |cx| cx.update(|cx| chat.read(cx).pending_permissions()) == 1);
    run.cx.update(|cx| chat.update(cx, |c, cx| c.answer_first(true, cx)));
    let done = run.wait(Duration::from_secs(15), |cx| transcript(cx, &chat).contains("42 tests"));
    run.check("une demande de permission s’affiche, et l’accord fait continuer Claude", ensure(asked && done, || format!("demande : {asked}, suite : {done}")));

    run.cx.update_window(run.window, |_, window, cx| chat.update(cx, |c, cx| c.search("tests", window, cx))).unwrap();
    let ok = run.wait(Duration::from_secs(5), |cx| cx.update(|cx| chat.read(cx).search_matches()) >= 2);
    let found = run.cx.update(|cx| chat.read(cx).search_matches());
    run.shot("04-chat-recherche");
    run.check("Ctrl+F trouve le texte dans la conversation", ensure(ok, || format!("{found} résultat(s)")));

    // ---- Editor ----------------------------------------------------------------------------------
    let readme = repo.join("README.md");
    run.ws(|ws, window, cx| ws.open_file_at("p1", readme.clone(), Some(3), None, window, cx));
    let ok = run.wait(Duration::from_secs(5), |cx| cx.update(|cx| workspace.read(cx).active_editor().map(|e| e.read(cx).cursor_line(cx))) == Some(2));
    run.check("un fichier s’ouvre à la ligne demandée (lien du chat)", ensure(ok, || "le curseur n’est pas sur la ligne 3".into()));
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| workspace.read(cx).active_editor().and_then(|e| e.read(cx).blame_label())).is_some_and(|l| l.starts_with("Toi")));
    let label = run.read(|ws, cx| ws.active_editor().and_then(|e| e.read(cx).blame_label()));
    run.shot("05-editeur-blame");
    run.check("le blame dit qui a modifié la ligne du curseur", ensure(ok, || format!("blame : {label:?}")));

    // ---- Git -------------------------------------------------------------------------------------
    run.ws(|ws, _, cx| ws.set_right_panel(true, cx));
    run.settle(Duration::from_millis(300));
    let panel = run.read(|ws, _| ws.active_git_panel()).expect("panneau Git");
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| workspace.read(cx).git_change_count()) == 2);
    let count = run.read(|ws, _| ws.git_change_count());
    run.check("l’onglet Git compte les fichiers modifiés", ensure(ok, || format!("compteur : {count}")));

    run.cx.update(|cx| panel.update(cx, |p, cx| p.open_merge("feat/x".into(), "main".into(), cx)));
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| panel.read(cx).merge_preview()).is_some());
    let preview = run.cx.update(|cx| panel.read(cx).merge_preview());
    run.shot("06-git-merge");
    run.check(
        "le merge annonce combien de commits il apporte",
        ensure(ok && matches!(preview, Some(Ok(p)) if p.commits == 1 && p.can_fast_forward), || format!("aperçu : {preview:?}")),
    );
    run.cx.update(|cx| panel.update(cx, |p, cx| p.run_merge(cx)));
    let ok = run.wait(Duration::from_secs(15), |cx| cx.update(|cx| panel.read(cx).merged()).is_some());
    let message = run.cx.update(|cx| panel.read(cx).last_message());
    run.check("le merge de feat/x dans main passe et propose la suite", ensure(ok, || format!("message : {message:?}")));
    run.settle(Duration::from_millis(500));
    run.cx.update(|cx| panel.update(cx, |p, cx| p.delete_merged(cx)));
    let ok = run.wait(Duration::from_secs(10), |cx| cx.update(|cx| panel.read(cx).merged()).is_some_and(|m| m.deleted));
    run.shot("07-git-apres-merge");
    let message = run.cx.update(|cx| panel.read(cx).last_message());
    run.check("la branche mergée se supprime depuis la suite du merge", ensure(ok, || format!("message : {message:?}")));

    // ---- Tabs ------------------------------------------------------------------------------------
    let tabs = run.read(|ws, _| ws.tab_ids());
    let keep = tabs.first().cloned().expect("onglet");
    let (closing, kept) = run.read(|ws, _| ws.close_group(&keep, CloseGroup::Others));
    run.ws(|ws, window, cx| ws.close_tabs(closing.clone(), &keep, window, cx));
    run.settle(Duration::from_millis(300));
    let left = run.read(|ws, _| ws.tab_ids());
    run.check("« Fermer les autres » ne garde que l’onglet cliqué", ensure(left == [keep.clone()] && kept == 0, || format!("{} onglets avant, restent {left:?} (gardés : {kept})", tabs.len())));

    // ---- Projects, layout, updates, menus ---------------------------------------------------------
    run.ws(|ws, window, cx| ws.add_project_path(&other, window, cx));
    let ids = run.read(|ws, _| ws.project_ids());
    let second = ids.get(1).cloned().unwrap_or_default();
    run.ws(|ws, _, cx| ws.drop_project(&second, "p1", cx));
    let order = run.read(|ws, _| ws.project_ids());
    run.check("un projet glissé sur un autre prend sa place", ensure(order.first() == Some(&second), || format!("ordre : {order:?}")));

    run.ws(|ws, _, cx| ws.set_right_panel(true, cx));
    run.read(|ws, _| ws.save_ui());
    let ui = capitaine::app::ui_state::UiState::load();
    run.check("la disposition est enregistrée pour le prochain lancement", ensure(ui.right_open && ui.right_view == "git" && ui.window.is_some(), || format!("{ui:?}")));

    let card = run.read(|ws, _| ws.update_card());
    run.cx.update(|cx| card.update(cx, |c, cx| c.check_on_demand(cx)));
    let ok = run.wait(Duration::from_secs(5), |cx| cx.update(|cx| card.read(cx).offered_version()).as_deref() == Some("9.9.9"));
    run.shot("08-mise-a-jour");
    run.check("« Rechercher les mises à jour… » trouve la nouvelle version", ensure(ok, || "pas de carte de mise à jour".into()));

    let menus = capitaine::app::actions::menus();
    let help = menus.iter().any(|m| m.name.as_ref() == "Aide" && m.items.iter().any(|i| matches!(i, MenuItem::Action { name, .. } if name.as_ref() == "Rechercher les mises à jour…")));
    run.check("le menu de l’application propose « Rechercher les mises à jour… »", ensure(help, || "absent du menu Aide".into()));

    // ---- Verdict ------------------------------------------------------------------------------------
    let failed: Vec<&String> = run.results.iter().filter(|(_, r)| r.is_err()).map(|(n, _)| n).collect();
    println!();
    println!("{} vérifications, {} échec(s)", run.results.len(), failed.len());
    run.cx.update(|cx| cx.quit());
    let _ = std::fs::remove_dir_all(&base);
    std::process::exit(if failed.is_empty() { 0 } else { 1 });
}
