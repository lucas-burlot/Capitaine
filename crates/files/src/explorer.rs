//! The file explorer in the right panel: the project's tree, colored by git, with an icon per
//! language. Files open in an editor tab; they can be dragged into a terminal or a chat. The search
//! field above it finds a file by a few letters of its path; while it holds a query, the results
//! replace the tree (↑ ↓ to choose, Enter to open, Escape to clear).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::fuzzy::{FileMatch, marked_ranges, search_files};
use super::{DirEntry, FileStatus, list_dir, status_of};
use ui::file_icons::file_icon;
use ui::widgets::small_icon_button;
use ui::{icons, theme};

pub enum ExplorerEvent {
    OpenFile(PathBuf),
    /// A file or folder was renamed or trashed: editor tabs on it follow.
    Moved {
        from: PathBuf,
        to: Option<PathBuf>,
    },
    /// "Insérer le chemin dans le terminal": typed into the active terminal (or chat).
    InsertPath(PathBuf),
}

/// A name being typed: a new file or folder in `dir`, or a new name for `path`.
enum Editing {
    Create { dir: PathBuf, folder: bool, input: Entity<InputState> },
    Rename { path: PathBuf, input: Entity<InputState> },
}

#[derive(Clone)]
struct Row {
    entry: DirEntry,
    depth: usize,
}

/// One line of the tree as drawn: an entry, or the name field of a new one.
#[derive(Clone)]
enum Line {
    Entry(Row),
    NameField(usize),
}

pub struct FileExplorer {
    root: PathBuf,
    expanded: HashSet<PathBuf>,
    children: HashMap<PathBuf, Vec<DirEntry>>,
    statuses: HashMap<String, FileStatus>,
    selected: Option<PathBuf>,
    editing: Option<Editing>,
    error: Option<String>,
    visible: bool,
    scroll: UniformListScrollHandle,
    lines: Vec<Line>,
    search: Search,
    _subscriptions: Vec<Subscription>,
    _poll: Task<()>,
}

/// The search field's state: the project's files, read when the field is used, and the matches.
struct Search {
    input: Entity<InputState>,
    query: String,
    /// None until first read.
    files: Option<Vec<String>>,
    read_at: Option<Instant>,
    reading: bool,
    found: Vec<FileMatch>,
    active: usize,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<ExplorerEvent> for FileExplorer {}

const POLL: Duration = Duration::from_secs(2);
const MAX_RESULTS: usize = 200;
// Agents add and remove files all the time: the list is read again when older than this.
const FILES_MAX_AGE: Duration = Duration::from_secs(5);

fn status_color(status: Option<FileStatus>) -> Hsla {
    match status {
        Some(FileStatus::Modified | FileStatus::Renamed) => theme::hex(0xe5c07b),
        Some(FileStatus::Added | FileStatus::Untracked) => theme::done(),
        Some(FileStatus::Deleted) => theme::danger(),
        Some(FileStatus::Conflict) => theme::waiting(),
        Some(FileStatus::Ignored) => theme::faint(),
        None => theme::fg(),
    }
}

impl FileExplorer {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Rechercher un fichier"));
        let search_subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                this.search.query = this.search.input.read(cx).value().trim().to_string();
                this.search.active = 0;
                this.search.scroll.scroll_to_item(0, ScrollStrategy::Top);
                this.find(cx);
                this.read_files(cx);
            }
            InputEvent::Focus => this.read_files(cx),
            InputEvent::PressEnter { .. } => this.open_active(cx),
            InputEvent::Blur => {}
        });
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                match this.update(cx, |this, cx| this.visible.then(|| this.refresh(cx))) {
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        });
        let mut this = Self {
            expanded: HashSet::from([root.clone()]),
            root,
            children: HashMap::new(),
            statuses: HashMap::new(),
            selected: None,
            editing: None,
            error: None,
            visible: false,
            scroll: UniformListScrollHandle::new(),
            lines: Vec::new(),
            search: Search {
                input,
                query: String::new(),
                files: None,
                read_at: None,
                reading: false,
                found: Vec::new(),
                active: 0,
                scroll: UniformListScrollHandle::new(),
            },
            _subscriptions: vec![search_subscription],
            _poll: poll,
        };
        this.refresh(cx);
        this
    }

    /// Reads the project's files for the search, unless a recent list is at hand.
    fn read_files(&mut self, cx: &mut Context<Self>) {
        if self.search.reading || self.search.read_at.is_some_and(|t| t.elapsed() < FILES_MAX_AGE) {
            return;
        }
        self.search.reading = true;
        let root = self.root.to_string_lossy().into_owned();
        cx.spawn(async move |this, cx| {
            let files = cx.background_executor().spawn(async move { super::project_files(&root) }).await;
            let _ = this.update(cx, |this, cx| {
                this.search.files = Some(files);
                this.search.read_at = Some(Instant::now());
                this.search.reading = false;
                this.find(cx);
            });
        })
        .detach();
    }

    /// The matches of the query, best first.
    fn find(&mut self, cx: &mut Context<Self>) {
        let search = &mut self.search;
        search.found = match &search.files {
            Some(files) if !search.query.is_empty() => search_files(&search.query, files, MAX_RESULTS),
            _ => Vec::new(),
        };
        search.active = search.active.min(search.found.len().saturating_sub(1));
        cx.notify();
    }

    fn move_active(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.search.found.len();
        if count == 0 {
            return;
        }
        // Wraps around, as before.
        self.search.active = (self.search.active as isize + step).rem_euclid(count as isize) as usize;
        self.search.scroll.scroll_to_item(self.search.active, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn open_active(&mut self, cx: &mut Context<Self>) {
        if let Some(found) = self.search.found.get(self.search.active) {
            cx.emit(ExplorerEvent::OpenFile(self.root.join(&found.path)));
        }
    }

    /// Escape: clears the query, or leaves the field when it's already empty.
    fn escape_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.input.read(cx).value().is_empty() {
            window.blur(cx);
        } else {
            self.search.input.update(cx, |state, cx| state.set_value("", window, cx));
            // Setting the value doesn't report a change: the results follow here.
            self.search.query.clear();
            self.find(cx);
        }
    }

    /// The search query and its results, best first (the end-to-end test).
    pub fn search_results(&self) -> (String, Vec<String>) {
        (self.search.query.clone(), self.search.found.iter().map(|f| f.path.clone()).collect())
    }

    /// Puts the cursor in the search field, its text selected.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.input.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible && !self.visible {
            self.refresh(cx);
        }
        self.visible = visible;
    }

    /// Reads the open folders and the git colors again; redraws only when something moved.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let dirs: Vec<PathBuf> = self.expanded.iter().cloned().collect();
        cx.spawn(async move |this, cx| {
            let (listings, statuses) = cx
                .background_executor()
                .spawn(async move {
                    let listings: HashMap<PathBuf, Vec<DirEntry>> =
                        dirs.into_iter().filter(|d| d.is_dir()).map(|d| (d.clone(), list_dir(&root, &d))).collect();
                    (listings, super::git_status(&root.to_string_lossy()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let changed =
                    this.statuses != statuses || listings.iter().any(|(d, l)| this.children.get(d) != Some(l));
                // Folders that vanished close.
                this.expanded.retain(|d| listings.contains_key(d) || !d.starts_with(&this.root) || d == &this.root);
                this.children.extend(listings);
                this.statuses = statuses;
                if changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if !self.expanded.remove(&dir) {
            self.expanded.insert(dir.clone());
            if !self.children.contains_key(&dir) {
                let root = self.root.clone();
                cx.spawn(async move |this, cx| {
                    let list = cx
                        .background_executor()
                        .spawn({
                            let dir = dir.clone();
                            async move { list_dir(&root, &dir) }
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.children.insert(dir, list);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Shows a file in the tree: its folders open, the row selected and scrolled to.
    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) {
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| d.starts_with(&self.root)) {
            self.expanded.insert(d.to_path_buf());
            dir = d.parent();
        }
        self.selected = Some(path.to_path_buf());
        self.refresh(cx);
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        self.push_rows(&self.root, 0, &mut rows);
        rows
    }

    fn push_rows(&self, dir: &Path, depth: usize, rows: &mut Vec<Row>) {
        let Some(entries) = self.children.get(dir) else { return };
        for entry in entries {
            rows.push(Row { entry: entry.clone(), depth });
            if entry.is_dir && self.expanded.contains(&entry.path) {
                self.push_rows(&entry.path, depth + 1, rows);
            }
        }
    }

    fn start_create(&mut self, dir: PathBuf, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.expanded.insert(dir.clone());
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if folder { "Nom du dossier" } else { "Nom du fichier" })
        });
        self.watch_input(&input, window, cx);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.editing = Some(Editing::Create { dir, folder, input });
        cx.notify();
    }

    fn start_rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        self.watch_input(&input, window, cx);
        input.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        self.editing = Some(Editing::Rename { path, input });
        cx.notify();
    }

    fn watch_input(&mut self, input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        let sub = cx.subscribe_in(input, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => this.finish_editing(true, cx),
            InputEvent::Blur => this.finish_editing(false, cx),
            _ => {}
        });
        self._subscriptions.push(sub);
    }

    fn finish_editing(&mut self, commit: bool, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else { return };
        cx.notify();
        if !commit {
            return;
        }
        match editing {
            Editing::Create { dir, folder, input } => {
                let name = input.read(cx).value().to_string();
                if name.trim().is_empty() {
                    return;
                }
                match super::create(&dir, &name, folder) {
                    Ok(path) => {
                        self.selected = Some(path.clone());
                        if !folder {
                            cx.emit(ExplorerEvent::OpenFile(path));
                        }
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            Editing::Rename { path, input } => {
                let name = input.read(cx).value().to_string();
                match super::rename(&path, &name) {
                    Ok(target) => {
                        self.selected = Some(target.clone());
                        cx.emit(ExplorerEvent::Moved { from: path, to: Some(target) });
                    }
                    Err(error) => self.error = Some(error),
                }
            }
        }
        self.refresh(cx);
    }

    fn duplicate(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match super::duplicate(&path) {
            Ok(copy) => {
                self.selected = Some(copy);
                self.error = None;
            }
            Err(error) => self.error = Some(format!("Duplication impossible : {error}")),
        }
        self.refresh(cx);
    }

    fn trash(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match super::trash(&path) {
            Ok(()) => cx.emit(ExplorerEvent::Moved { from: path, to: None }),
            Err(error) => self.error = Some(format!("Mise à la corbeille impossible : {error}")),
        }
        self.refresh(cx);
    }

    fn render_name_field(&self, input: &Entity<InputState>, depth: usize) -> AnyElement {
        div()
            .h(px(24.))
            .pl(px(8. + 14. * depth as f32 + 20.))
            .pr_2()
            .flex()
            .items_center()
            .child(Input::new(input).xsmall())
            .into_any_element()
    }

    fn render_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let entry = &row.entry;
        if let Some(Editing::Rename { path, input }) = &self.editing
            && *path == entry.path
        {
            return self.render_name_field(input, row.depth);
        }
        let open = entry.is_dir && self.expanded.contains(&entry.path);
        let status = status_of(&self.statuses, &entry.rel_path, entry.is_dir);
        let selected = self.selected.as_ref() == Some(&entry.path);
        let path = entry.path.clone();
        let is_dir = entry.is_dir;
        let entity = cx.entity();
        let drag = ui::drag::DraggedPaths(vec![entry.path.clone()]);
        let row_el = div()
            .id(SharedString::from(format!("file-{}", entry.rel_path)))
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(24.))
            .pl(px(8. + 14. * row.depth as f32))
            .pr_2()
            .cursor_pointer()
            .text_size(px(13.))
            .when(selected, |d| d.bg(theme::panel_2()))
            .hover(|d| d.bg(theme::panel_2()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(path.clone());
                if is_dir {
                    this.toggle(path.clone(), cx);
                } else {
                    cx.emit(ExplorerEvent::OpenFile(path.clone()));
                }
                cx.notify();
            }))
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .child(div().w(px(12.)).flex_shrink_0().when(entry.is_dir, |d| {
                d.child(
                    icons::icon(if open { "chevron-down" } else { "chevron-right" })
                        .size(px(11.))
                        .text_color(theme::faint()),
                )
            }))
            .child(file_icon(&entry.name, entry.is_dir, open))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(status_color(status))
                    .when(status == Some(FileStatus::Deleted), |d| d.line_through())
                    .child(entry.name.clone()),
            );
        let (menu_path, menu_dir) = (
            entry.path.clone(),
            if entry.is_dir {
                entry.path.clone()
            } else {
                entry.path.parent().map(Path::to_path_buf).unwrap_or_default()
            },
        );
        let rel = entry.rel_path.clone();
        row_el
            .context_menu(move |menu, _, _| {
                let (e1, e2, e3, e4, e6) =
                    (entity.clone(), entity.clone(), entity.clone(), entity.clone(), entity.clone());
                let (d1, d2, p1, p3, p4) =
                    (menu_dir.clone(), menu_dir.clone(), menu_path.clone(), menu_path.clone(), menu_path.clone());
                let menu = menu.when(!is_dir, |menu| open_items(menu, &entity, &menu_path).separator());
                let menu = menu
                    .item(PopupMenuItem::new("Nouveau fichier").on_click(move |_, window, cx| {
                        e1.update(cx, |this, cx| this.start_create(d1.clone(), false, window, cx))
                    }))
                    .item(PopupMenuItem::new("Nouveau dossier").on_click(move |_, window, cx| {
                        e2.update(cx, |this, cx| this.start_create(d2.clone(), true, window, cx))
                    }))
                    .separator()
                    .item(PopupMenuItem::new("Renommer").on_click(move |_, window, cx| {
                        e3.update(cx, |this, cx| this.start_rename(p1.clone(), window, cx))
                    }))
                    .item(
                        PopupMenuItem::new("Dupliquer")
                            .on_click(move |_, _, cx| e6.update(cx, |this, cx| this.duplicate(p4.clone(), cx))),
                    )
                    .item(
                        PopupMenuItem::new("Mettre à la corbeille")
                            .on_click(move |_, _, cx| e4.update(cx, |this, cx| this.trash(p3.clone(), cx))),
                    );
                path_items(menu.separator(), &entity, &menu_path, &rel)
            })
            .into_any_element()
    }

    /// One search result: the file name, then its folder; the matched letters stand out.
    fn render_result(&self, ix: usize, found: &FileMatch, cx: &mut Context<Self>) -> AnyElement {
        let name_start = found.name_start();
        let (folder, name) = match found.path.rfind('/') {
            Some(at) => (found.path[..at].to_string(), found.path[at + 1..].to_string()),
            None => (String::new(), found.path.clone()),
        };
        let marked = HighlightStyle {
            color: Some(theme::accent()),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let styled = |text: &str, offset: usize| {
            StyledText::new(text.to_string())
                .with_highlights(marked_ranges(text, offset, &found.positions).into_iter().map(|r| (r, marked)))
        };
        let path = self.root.join(&found.path);
        let ignored = status_of(&self.statuses, &found.path, false) == Some(FileStatus::Ignored);
        let active = ix == self.search.active;
        let entity = cx.entity();
        let (menu_path, rel) = (path.clone(), found.path.clone());
        div()
            .id(SharedString::from(format!("found-{}", found.path)))
            .w_full()
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(24.))
            .px_3()
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(if active { theme::fg() } else { theme::muted() })
            .when(active, |d| d.bg(theme::panel_2()))
            // Git-ignored files (.env…) are listed too, faded as in the tree.
            .when(ignored, |d| d.opacity(0.45))
            .tooltip({
                let path = found.path.clone();
                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
            })
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.search.active != ix {
                    this.search.active = ix;
                    cx.notify();
                }
            }))
            .on_click(cx.listener({
                let path = path.clone();
                move |_, _, _, cx| cx.emit(ExplorerEvent::OpenFile(path.clone()))
            }))
            .on_drag(ui::drag::DraggedPaths(vec![path.clone()]), |drag, _, _, cx| cx.new(|_| drag.clone()))
            .context_menu(move |menu, _, _| {
                path_items(open_items(menu, &entity, &menu_path).separator(), &entity, &menu_path, &rel)
            })
            .child(file_icon(&name, false, false))
            .child(div().flex_shrink_0().max_w_full().truncate().child(styled(&name, name_start)))
            .when(!folder.is_empty(), |d| {
                // The end of a long folder path is the telling part: it's the start that gets cut.
                d.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_ellipsis_start()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(styled(&folder, 0)),
                )
            })
            .into_any_element()
    }

    fn render_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.search.found.len();
        let note = |text: &'static str| {
            div().px_3().py_1().text_size(px(12.)).text_color(theme::faint()).child(text).into_any_element()
        };
        if self.search.files.is_none() {
            return note("Recherche…");
        }
        if count == 0 {
            return note("Aucun fichier ne correspond");
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                uniform_list(
                    "file-search-results",
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| {
                                let found = this.search.found.get(i)?;
                                // A clone of one match per visible row: cheap, and frees `this`.
                                let found = found.clone();
                                Some(this.render_result(i, &found, cx))
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.search.scroll)
                .flex_1(),
            )
            .when(count == MAX_RESULTS, |d| {
                d.child(div().px_3().py_1().text_size(px(11.)).text_color(theme::faint()).child(format!(
                    "Les {MAX_RESULTS} meilleurs résultats : précise ta recherche pour voir les autres."
                )))
            })
            .into_any_element()
    }
}

/// "Ouvrir dans l’éditeur" and "Ouvrir avec l’application par défaut", for a file.
fn open_items(menu: PopupMenu, entity: &Entity<FileExplorer>, path: &Path) -> PopupMenu {
    let (entity, open, system) = (entity.clone(), path.to_path_buf(), path.to_path_buf());
    menu.item(
        PopupMenuItem::new("Ouvrir dans l’éditeur")
            .on_click(move |_, _, cx| entity.update(cx, |_, cx| cx.emit(ExplorerEvent::OpenFile(open.clone())))),
    )
    .item(
        PopupMenuItem::new("Ouvrir avec l’application par défaut")
            .on_click(move |_, _, cx| cx.open_with_system(&system)),
    )
}

/// The path's own actions: into the terminal, to the clipboard, in the file manager.
fn path_items(menu: PopupMenu, entity: &Entity<FileExplorer>, path: &Path, rel: &str) -> PopupMenu {
    let (entity, insert, reveal) = (entity.clone(), path.to_path_buf(), path.to_path_buf());
    let (abs, rel) = (path.to_string_lossy().into_owned(), rel.to_string());
    menu.item(
        PopupMenuItem::new("Insérer le chemin dans le terminal")
            .on_click(move |_, _, cx| entity.update(cx, |_, cx| cx.emit(ExplorerEvent::InsertPath(insert.clone())))),
    )
    .item(
        PopupMenuItem::new("Copier le chemin")
            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(abs.clone()))),
    )
    .item(
        PopupMenuItem::new("Copier le chemin relatif")
            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(rel.clone()))),
    )
    .separator()
    .item(
        PopupMenuItem::new(if cfg!(target_os = "macos") {
            "Afficher dans le Finder"
        } else {
            "Afficher dans le gestionnaire de fichiers"
        })
        .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
    )
}

impl Render for FileExplorer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let creating = match &self.editing {
            Some(Editing::Create { dir, .. }) => Some(dir.clone()),
            _ => None,
        };
        // The name field of a new entry goes at the top of its folder.
        let mut lines = Vec::new();
        if creating.as_ref() == Some(&self.root) {
            lines.push(Line::NameField(0));
        }
        for row in self.rows() {
            let opens_here = creating.as_ref() == Some(&row.entry.path);
            let depth = row.depth;
            lines.push(Line::Entry(row));
            if opens_here {
                lines.push(Line::NameField(depth + 1));
            }
        }
        let count = lines.len();
        self.lines = lines;
        let searching = !self.search.query.is_empty();
        let root = self.root.clone();
        let root2 = self.root.clone();
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .h(px(30.))
                    .px_2()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::muted())
                    .child(
                        div().flex_1().truncate().child(
                            self.root.file_name().map(|n| n.to_string_lossy().to_uppercase()).unwrap_or_default(),
                        ),
                    )
                    .child(small_icon_button("new-file", "file-plus", "Nouveau fichier").on_click(
                        cx.listener(move |this, _, window, cx| this.start_create(root.clone(), false, window, cx)),
                    ))
                    .child(small_icon_button("new-folder", "folder-plus", "Nouveau dossier").on_click(
                        cx.listener(move |this, _, window, cx| this.start_create(root2.clone(), true, window, cx)),
                    ))
                    .child(small_icon_button("collapse", "chevrons-up-down", "Tout replier").on_click(cx.listener(
                        |this, _, _, cx| {
                            let root = this.root.clone();
                            this.expanded.retain(|d| *d == root);
                            cx.notify();
                        },
                    )))
                    .child(
                        small_icon_button("refresh-files", "refresh-cw", "Rafraîchir")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    div()
                        .id("explorer-error")
                        .mx_2()
                        .mb_1()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(theme::danger().opacity(0.08))
                        .text_size(px(12.))
                        .text_color(theme::danger_text())
                        .child(error)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.error = None;
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .id("file-search")
                    .flex_shrink_0()
                    .px_2()
                    .pb_1()
                    // Before the field's own handling (cursor moves, Escape): they drive the results.
                    .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                        if !this.search.query.is_empty() {
                            this.move_active(-1, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                        if !this.search.query.is_empty() {
                            this.move_active(1, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                        this.escape_search(window, cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        Input::new(&self.search.input)
                            .xsmall()
                            .prefix(icons::icon("search").size(px(13.)).text_color(theme::faint()))
                            .cleanable(true),
                    ),
            )
            .when(searching, |d| d.child(self.render_results(cx)))
            .when(!searching, |d| {
                d.child(
                    uniform_list(
                        "files",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|i| match this.lines.get(i).cloned() {
                                    Some(Line::Entry(row)) => this.render_row(&row, cx),
                                    Some(Line::NameField(depth)) => match &this.editing {
                                        Some(Editing::Create { input, .. }) => {
                                            this.render_name_field(&input.clone(), depth)
                                        }
                                        _ => div().into_any_element(),
                                    },
                                    None => div().into_any_element(),
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .flex_1(),
                )
            })
    }
}
