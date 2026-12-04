//! The file explorer in the right panel: the project's tree, colored by git, with an icon per
//! language. Files open in an editor tab; they can be dragged into a terminal or a chat.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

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
    _subscriptions: Vec<Subscription>,
    _poll: Task<()>,
}

impl EventEmitter<ExplorerEvent> for FileExplorer {}

const POLL: Duration = Duration::from_secs(2);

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
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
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
            _subscriptions: Vec::new(),
            _poll: poll,
        };
        this.refresh(cx);
        this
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
                let (e1, e2, e3, e4, e5, e6, e7) = (
                    entity.clone(),
                    entity.clone(),
                    entity.clone(),
                    entity.clone(),
                    entity.clone(),
                    entity.clone(),
                    entity.clone(),
                );
                let (d1, d2, p1, p2, p3, p4, p5, p6, p7) = (
                    menu_dir.clone(),
                    menu_dir.clone(),
                    menu_path.clone(),
                    menu_path.clone(),
                    menu_path.clone(),
                    menu_path.clone(),
                    menu_path.clone(),
                    menu_path.clone(),
                    menu_path.clone(),
                );
                let (abs, rel) = (menu_path.to_string_lossy().into_owned(), rel.clone());
                menu.when(!is_dir, |menu| {
                    menu.item(
                        PopupMenuItem::new("Ouvrir dans l’éditeur").on_click(move |_, _, cx| {
                            e5.update(cx, |_, cx| cx.emit(ExplorerEvent::OpenFile(p5.clone())))
                        }),
                    )
                    .item(
                        PopupMenuItem::new("Ouvrir avec l’application par défaut")
                            .on_click(move |_, _, cx| cx.open_with_system(&p6)),
                    )
                    .separator()
                })
                .item(PopupMenuItem::new("Nouveau fichier").on_click(move |_, window, cx| {
                    e1.update(cx, |this, cx| this.start_create(d1.clone(), false, window, cx))
                }))
                .item(PopupMenuItem::new("Nouveau dossier").on_click(move |_, window, cx| {
                    e2.update(cx, |this, cx| this.start_create(d2.clone(), true, window, cx))
                }))
                .separator()
                .item(
                    PopupMenuItem::new("Renommer").on_click(move |_, window, cx| {
                        e3.update(cx, |this, cx| this.start_rename(p1.clone(), window, cx))
                    }),
                )
                .item(
                    PopupMenuItem::new("Dupliquer")
                        .on_click(move |_, _, cx| e6.update(cx, |this, cx| this.duplicate(p4.clone(), cx))),
                )
                .item(
                    PopupMenuItem::new("Mettre à la corbeille")
                        .on_click(move |_, _, cx| e4.update(cx, |this, cx| this.trash(p3.clone(), cx))),
                )
                .separator()
                .item(
                    PopupMenuItem::new("Insérer le chemin dans le terminal").on_click(move |_, _, cx| {
                        e7.update(cx, |_, cx| cx.emit(ExplorerEvent::InsertPath(p7.clone())))
                    }),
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
                    .on_click(move |_, _, cx| cx.reveal_path(&p2)),
                )
            })
            .into_any_element()
    }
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
    }
}
