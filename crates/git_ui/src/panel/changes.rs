//! The changed files, staged or not, as a list or a tree of folders, with their actions.

use super::*;

impl GitPanel {
    /// Opens the diff of the first change listed (a conflict first): the review opens on it. False
    /// while the status isn't read yet.
    pub fn open_first_change(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(status) = self.status.clone() else { return false };
        if let Some(change) = status.conflicts.first() {
            self.open_change(change, Area::Conflict, cx);
        } else if let Some(change) =
            status.unstaged.iter().find(|c| c.kind != ChangeKind::Untracked).or(status.unstaged.first())
        {
            self.open_change(change, Area::Unstaged, cx);
        } else if let Some(change) = status.staged.first() {
            self.open_change(change, Area::Staged, cx);
        }
        true
    }

    pub(super) fn stage(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.quiet(cx, move |root| git::stage(root, &paths));
    }

    pub(super) fn unstage(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        self.quiet(cx, move |root| git::unstage(root, &paths));
    }

    pub(super) fn open_change(&mut self, change: &Change, area: Area, cx: &mut Context<Self>) {
        let Some(root) = self.root() else { return };
        let path = change.path.clone();
        let (original, modified, area_label) = match area {
            Area::Staged => {
                (Side::Head(change.orig_path.clone().unwrap_or(path.clone())), Side::Index(path.clone()), "indexé")
            }
            // The working copy holds the conflict markers to resolve.
            Area::Conflict => (Side::Head(path.clone()), Side::Worktree(path.clone()), "conflit"),
            Area::Unstaged if change.kind == ChangeKind::Untracked => {
                (Side::Empty, Side::Worktree(path.clone()), "nouveau")
            }
            Area::Unstaged => (Side::Index(path.clone()), Side::Worktree(path.clone()), "modifié"),
        };
        let key = format!("{area_label}::{path}");
        let (name, _) = split_path(&path);
        cx.emit(GitPanelEvent::OpenDiff(Box::new(DiffRequest {
            key,
            title: format!("{name} ({area_label})"),
            repo_root: root,
            path,
            original,
            modified,
            resolution: None,
        })));
    }

    pub(super) fn render_section(
        &mut self,
        key: &'static str,
        title: &'static str,
        changes: Vec<Change>,
        area: Area,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if changes.is_empty() {
            return None;
        }
        let open = !self.closed_sections.contains(key);
        let paths: Vec<String> = changes.iter().map(|c| c.path.clone()).collect();
        let count = changes.len();
        let tree = self.tree.then(|| build_tree(&changes));
        let folders: Vec<String> = tree
            .as_deref()
            .map(folder_paths)
            .unwrap_or_default()
            .into_iter()
            .map(|p| format!("{}:{p}", area_key(area)))
            .collect();
        let is_tree = self.tree;
        let header = div()
            .id(SharedString::from(format!("section-{key}")))
            .group("section")
            .flex()
            .items_center()
            .gap_1()
            .h(px(26.))
            .px_2()
            .cursor_pointer()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::muted())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.closed_sections.remove(key) {
                    this.closed_sections.insert(key);
                }
                cx.notify();
            }))
            .child(icons::icon(if open { "chevron-down" } else { "chevron-right" }).size(px(11.)))
            .child(title.to_uppercase())
            .child(div().rounded_full().bg(theme::line()).px_1p5().text_size(px(10.)).child(count.to_string()))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .invisible()
                    .group_hover("section", |d| d.visible())
                    .when(!folders.is_empty(), |d| {
                        d.child(
                            small_icon_button(
                                SharedString::from(format!("collapse-{key}")),
                                "chevrons-up-down",
                                "Replier tous les dossiers",
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.collapsed.extend(folders.clone());
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        small_icon_button(
                            SharedString::from(format!("view-{key}")),
                            if is_tree { "list" } else { "list-tree" },
                            if is_tree { "Afficher en liste" } else { "Afficher par dossiers" },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.tree = !this.tree;
                            let tree = this.tree;
                            UiState::update(|s| s.git_tree = tree);
                            cx.notify();
                        })),
                    )
                    .map(|d| match area {
                        Area::Staged => d.child(small_icon_button("unstage-all", "minus", "Tout désindexer").on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.unstage(paths.clone(), cx);
                            }),
                        )),
                        Area::Unstaged => d
                            .child(
                                small_icon_button("stash-all", "archive", "Mettre les modifications de côté (stash)…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.open_stash_form(window, cx);
                                    })),
                            )
                            .child(small_icon_button("stage-all", "plus", "Tout indexer").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.stage(paths.clone(), cx);
                                },
                            ))),
                        Area::Conflict => d,
                    }),
            );
        let rows: Vec<AnyElement> = match (open, tree) {
            (false, _) => Vec::new(),
            (true, Some(nodes)) => self.render_nodes(&nodes, area, 0, cx),
            (true, None) => changes.iter().map(|c| self.render_change(c, area, None, cx)).collect(),
        };
        Some(div().flex().flex_col().child(header).children(rows))
    }

    pub(super) fn render_nodes(
        &mut self,
        nodes: &[Node],
        area: Area,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for node in nodes {
            match node {
                Node::File(change) => rows.push(self.render_change(change, area, Some(depth), cx)),
                Node::Folder { name, path, children, changes } => {
                    let key = format!("{}:{path}", area_key(area));
                    let expanded = !self.collapsed.contains(&key);
                    rows.push(self.render_folder(name, path, changes, area, depth, expanded, key, cx));
                    if expanded {
                        rows.extend(self.render_nodes(children, area, depth + 1, cx));
                    }
                }
            }
        }
        rows
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_folder(
        &mut self,
        name: &str,
        path: &str,
        changes: &[Change],
        area: Area,
        depth: usize,
        expanded: bool,
        key: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let paths: Vec<String> = changes.iter().map(|c| c.path.clone()).collect();
        let count = changes.len();
        let id = format!("folder-{key}");
        let folder = path.to_string();
        div()
            .id(SharedString::from(id))
            .group("folder")
            .flex()
            .items_center()
            .gap_1()
            .h(px(22.))
            .pl(px(10. + depth as f32 * 12.))
            .pr_1()
            .cursor_pointer()
            .text_size(px(12.))
            .hover(|d| d.bg(theme::panel_2()))
            .tooltip({
                let tip: SharedString =
                    format!("{path}\n{count} fichier{s} modifié{s}", s = if count > 1 { "s" } else { "" }).into();
                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed.remove(&key) {
                    this.collapsed.insert(key.clone());
                }
                cx.notify();
            }))
            .child(
                icons::icon(if expanded { "chevron-down" } else { "chevron-right" })
                    .size(px(11.))
                    .text_color(theme::faint()),
            )
            .child(ui::file_icons::file_icon(name.rsplit('/').next().unwrap_or(name), true, expanded).size(px(14.)))
            .child(div().min_w_0().flex_1().truncate().text_color(theme::fg()).child(name.to_string()))
            .child(div().flex().flex_shrink_0().invisible().group_hover("folder", |d| d.visible()).map(|d| {
                let (p1, p2) = (paths.clone(), paths.clone());
                let id = |what: &str| SharedString::from(format!("{what}-{}-{folder}", area_key(area)));
                match area {
                    Area::Staged => {
                        d.child(small_icon_button(id("unstage-dir"), "minus", "Désindexer le dossier").on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.unstage(p1.clone(), cx);
                            }),
                        ))
                    }
                    Area::Unstaged => d
                        .child(
                            small_icon_button(
                                id("stash-dir"),
                                "archive",
                                "Stasher ce dossier seul (le reste ne bouge pas)",
                            )
                            .on_click(cx.listener({
                                let folder = folder.clone();
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.stash_form = None;
                                    this.save_stash_named(p2.clone(), folder.clone(), cx);
                                }
                            })),
                        )
                        .child(small_icon_button(id("stage-dir"), "plus", "Indexer le dossier").on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.stage(p1.clone(), cx);
                            },
                        ))),
                    Area::Conflict => d.child(
                        small_icon_button(
                            id("resolved-dir"),
                            "check",
                            "Marquer tout le dossier comme résolu (indexer les fichiers tels quels)",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.stage(p1.clone(), cx);
                        })),
                    ),
                }
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(18.))
                    .text_right()
                    .text_size(px(11.))
                    .text_color(theme::faint())
                    .child(count.to_string()),
            )
            .into_any_element()
    }

    /// One changed file; `depth` in the folder tree (indented, without its folder beside the name).
    pub(super) fn render_change(
        &mut self,
        change: &Change,
        area: Area,
        depth: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (name, dir) = split_path(&change.path);
        let path = change.path.clone();
        let id = format!(
            "{}-{}",
            match area {
                Area::Conflict => "c",
                Area::Staged => "s",
                Area::Unstaged => "u",
            },
            change.path
        );
        let resolution = self.resolutions.get(&change.path).cloned();
        let open_change = change.clone();
        let markers = matches!(change.conflict_code.as_deref(), Some("UU") | Some("AA"));
        div()
            .id(SharedString::from(id))
            .group("change")
            .flex()
            .items_center()
            .when(depth.is_none(), |d| d.gap_1p5().pl(px(22.)))
            // In the tree: under the folder's chevron, the file's icon in place of its folder.
            .when_some(depth, |d, depth| {
                d.gap_1()
                    .pl(px(10. + depth as f32 * 12.))
                    .child(div().w(px(11.)).flex_shrink_0())
                    .child(ui::file_icons::file_icon(name, false, false).size(px(14.)))
            })
            .h(px(if depth.is_some() { 22. } else { 24. }))
            .pr_1()
            .cursor_pointer()
            .text_size(px(12.))
            .hover(|d| d.bg(theme::panel_2()))
            .tooltip({
                let tip: SharedString = format!(
                    "{}{}\nClic : voir le diff",
                    change.orig_path.as_ref().map(|o| format!("{o} → ")).unwrap_or_default(),
                    change.path
                )
                .into();
                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| this.open_change(&open_change, area, cx)))
            .child(
                div()
                    .min_w_0()
                    .when(depth.is_some(), |d| d.flex_1())
                    .flex_shrink(1.)
                    .truncate()
                    .text_color(if change.kind == ChangeKind::Deleted { theme::muted() } else { theme::fg() })
                    .when(change.kind == ChangeKind::Deleted, |d| d.line_through())
                    .child(name.to_string()),
            )
            .when(depth.is_none(), |d| {
                d.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(theme::faint())
                        .child(dir.to_string()),
                )
            })
            .when_some(resolution, |d, r| {
                d.child(match r {
                    Resolution::Working => {
                        div().flex_shrink_0().child(Spinner::new().xsmall().color(theme::accent())).into_any_element()
                    }
                    Resolution::Failed(error) => div()
                        .id(SharedString::from(format!("failed-{path}")))
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(theme::danger())
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(format!("Résolution IA impossible : {error}"))
                                .build(window, cx)
                        })
                        .child("échec")
                        .into_any_element(),
                    Resolution::Ready(..) => {
                        let p = path.clone();
                        div()
                            .id(SharedString::from(format!("ready-{path}")))
                            .flex_shrink_0()
                            .px_1()
                            .rounded_sm()
                            .text_size(px(11.))
                            .text_color(theme::accent())
                            .hover(|d| d.bg(theme::line()))
                            .child("À relire")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.review_resolution(&p, cx);
                            }))
                            .into_any_element()
                    }
                })
            })
            .child(div().flex().flex_shrink_0().invisible().group_hover("change", |d| d.visible()).map(|d| {
                let (p1, p2, p3) = (path.clone(), path.clone(), path.clone());
                match area {
                    Area::Staged => d.child(
                        small_icon_button(SharedString::from(format!("unstage-{path}")), "minus", "Désindexer")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.unstage(vec![p1.clone()], cx);
                            })),
                    ),
                    Area::Unstaged => d
                        .child(
                            small_icon_button(
                                SharedString::from(format!("stash-{path}")),
                                "archive",
                                "Stasher ce fichier seul (le reste ne bouge pas)",
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.stash_form = None;
                                this.save_stash_named(vec![p2.clone()], p2.clone(), cx);
                            })),
                        )
                        .child(
                            small_icon_button(SharedString::from(format!("stage-{path}")), "plus", "Indexer").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.stage(vec![p1.clone()], cx);
                                }),
                            ),
                        ),
                    Area::Conflict => d
                        .when(markers, |d| {
                            d.child(
                                small_icon_button(
                                    SharedString::from(format!("ai-{path}")),
                                    "sparkles",
                                    "Résoudre avec l’IA (tu valides la proposition avant qu’elle soit appliquée)",
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.resolve_with_ai(p3.clone(), cx);
                                })),
                            )
                        })
                        .child(
                            small_icon_button(
                                SharedString::from(format!("ours-{path}")),
                                "arrow-left",
                                "Garder ma version (HEAD)",
                            )
                            .on_click(cx.listener({
                                let p = path.clone();
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let p = p.clone();
                                    this.act("Résolution…", cx, move |root| {
                                        git::take_side(root, &p, false).map(|_| format!("Ta version gardée : {p}"))
                                    });
                                }
                            })),
                        )
                        .child(
                            small_icon_button(
                                SharedString::from(format!("theirs-{path}")),
                                "arrow-right",
                                "Garder la version entrante",
                            )
                            .on_click(cx.listener({
                                let p = path.clone();
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let p = p.clone();
                                    this.act("Résolution…", cx, move |root| {
                                        git::take_side(root, &p, true).map(|_| format!("Version entrante gardée : {p}"))
                                    });
                                }
                            })),
                        )
                        .child(
                            small_icon_button(
                                SharedString::from(format!("resolved-{path}")),
                                "check",
                                "Marquer comme résolu (indexer le fichier tel quel)",
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.stage(vec![p2.clone()], cx);
                            })),
                        ),
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_1()
                    .text_size(px(11.))
                    .when_some(change.added.filter(|n| *n > 0), |d, n| {
                        d.child(div().text_color(theme::done()).child(format!("+{n}")))
                    })
                    .when_some(change.removed.filter(|n| *n > 0), |d, n| {
                        d.child(div().text_color(theme::danger()).child(format!("−{n}")))
                    })
                    .child(
                        div()
                            .w(px(12.))
                            .text_center()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(kind_color(change.kind))
                            .child(change.kind.letter()),
                    ),
            )
            .into_any_element()
    }
}
