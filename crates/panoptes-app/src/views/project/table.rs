//! The tables: the repository-by-category matrix and one repository's
//! category columns of check cards.

use super::*;

impl ProjectPageView {
    /// The matrix: a row per repository, a column per category.
    pub(super) fn matrix_table(
        &self,
        page: &ProjectPage,
        rows: &Matrix,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut table = div()
            .debug_selector(|| "project-matrix".into())
            .w(px(MATRIX_WIDTH))
            .flex_none()
            .flex()
            .flex_col();
        let mut header = div()
            .w_full()
            .flex()
            .flex_none()
            .items_end()
            .gap(px(MATRIX_GAP))
            .pb(px(4.))
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .w(px(ROW_NAME_WIDTH))
                    .flex_none()
                    .child(text("REPOSITORY").t_caption().text_color(p.ink_faint)),
            );
        for category in CATEGORIES {
            header = header.child(self.matrix_column_header(category, p, cx));
        }
        header = header.child(
            div()
                .w(px(ROW_COUNT_WIDTH))
                .flex_none()
                .child(text("CHECKS").t_caption().text_color(p.ink_faint)),
        );
        table = table.child(header);
        for row in &rows.rows {
            table = table.child(self.matrix_row(page, row, p, cx));
        }
        // The columns keep their width, so the matrix scrolls sideways
        // rather than squeezing seven categories into the page.
        div()
            .id("project-matrix-scroll")
            .debug_selector(|| "project-matrix-scroll".into())
            .overflow_x_scroll()
            .pb(px(4.))
            .child(table)
    }

    /// One category's heading, which keeps only that category.
    pub(super) fn matrix_column_header(
        &self,
        category: Category,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let key = format!("matrix-column:{}", category_id(category));
        let selector = key.clone();
        let id = SharedString::from(selector.clone());
        let selected = self.category == Some(category);
        let (ink, bg) = if selected {
            (p.ink, p.surface_raised)
        } else {
            (p.ink_faint, transparent_black())
        };
        let hover = (p.line_strong, p.ink);
        let choose = self.category_click(category, cx);
        let el = div()
            .id(id)
            .debug_selector(move || selector)
            .w(px(CELL_WIDTH))
            .flex_none()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(RADIUS_XS))
            .bg(bg)
            .text_color(ink)
            .t_caption()
            .hover(move |s| s.bg(hover.0).text_color(hover.1))
            .child(text(category_title(category)));
        interactive(
            el,
            self.focus.get(&key),
            format!("{} column", category_title(category)),
            choose,
            move |s| s.bg(hover.0).text_color(hover.1),
        )
    }

    /// One repository's row: its name, one cell per category, then its
    /// counts.
    pub(super) fn matrix_row(
        &self,
        page: &ProjectPage,
        row: &MatrixRow,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let selector = format!("matrix-row:{}", row.repo.display());
        let name_key = format!("matrix-name:{}", row.repo.display());
        let name_selector = name_key.clone();
        let hover = p.surface_raised;
        let name_click = self.row_click(&row.repo, cx);
        let name = div()
            .id(SharedString::from(name_selector.clone()))
            .debug_selector(move || name_selector)
            .w(px(ROW_NAME_WIDTH))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(6.))
            .py(px(2.))
            .rounded(px(RADIUS_XS))
            .hover(move |s| s.bg(hover))
            .child(optic(
                "matrix",
                OpticState::for_scan(row.scanned),
                OPTIC_ROW,
                p,
            ));
        let name = name.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .t_body_strong()
                        .text_color(p.ink)
                        .child(text(row.name.clone())),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .t_caption()
                        .text_color(p.ink_faint)
                        .child(text(if row.scanned {
                            row.repo.display().to_string()
                        } else {
                            "not scanned yet".to_string()
                        })),
                ),
        );
        let mut line = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(MATRIX_GAP))
            .py(px(4.))
            .border_b_1()
            .border_color(p.line)
            .child(interactive(
                name,
                self.focus.get(&name_key),
                format!("{} repository", row.name),
                name_click,
                move |s| s.bg(hover),
            ));
        for category in CATEGORIES {
            line = line.child(self.matrix_cell(page, row, category, p, cx));
        }
        line.child(
            div()
                .w(px(ROW_COUNT_WIDTH))
                .flex_none()
                .px(px(6.))
                .flex()
                .flex_col()
                .child(
                    text(if !row.scanned {
                        "not scanned yet".to_string()
                    } else if row.total == 0 {
                        "no checks discovered".to_string()
                    } else {
                        filtered_line(row.matched, row.total)
                    })
                    .t_caption()
                    .text_color(p.ink_muted),
                )
                .child(
                    text(if row.ci > 0 {
                        format!("{} in CI", row.ci)
                    } else {
                        String::new()
                    })
                    .t_caption()
                    .text_color(p.ink_faint),
                ),
        )
    }

    /// One cell: a count that opens its repository focused on the category,
    /// or the mark saying the category is empty or unscanned.
    pub(super) fn matrix_cell(
        &self,
        page: &ProjectPage,
        row: &MatrixRow,
        category: Category,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let cell = row.cell(category);
        let selector = matrix_cell_selector(&row.repo, category);
        let selected = self.category == Some(category);
        let bg = if selected {
            p.surface_raised
        } else {
            transparent_black()
        };
        let base = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .w(px(CELL_WIDTH))
            .flex_none()
            .px(px(6.))
            .py(px(6.))
            .rounded(px(RADIUS_XS))
            .bg(bg)
            .t_small();
        match cell {
            MatrixCell::Present(_) => {
                let hover = p.surface_raised;
                let open = self.open_cell(page, &row.repo, category, cx);
                let key = matrix_cell_selector(&row.repo, category);
                let el = base
                    .text_color(p.ink)
                    .hover(move |s| s.bg(hover))
                    .child(text(cell_text(cell)));
                interactive(
                    el,
                    self.focus.get(&key),
                    format!(
                        "{} · {}: {}",
                        row.name,
                        category_title(category),
                        cell_text(cell)
                    ),
                    open,
                    move |s| s.bg(hover),
                )
            }
            MatrixCell::NotScanned | MatrixCell::Absent => {
                base.text_color(p.ink_faint).child(text(cell_text(cell)))
            }
        }
    }

    /// One repository's category columns, scrolling sideways when they
    /// overflow.
    pub(super) fn repository_table(
        &self,
        page: &ProjectPage,
        filters: &Filters,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let mut col = div().flex().flex_col();
        let Some(folder) = page.boards.first() else {
            return col;
        };
        let Some(board) = &folder.board else {
            return col.child(missing(&base_name(&folder.folder), "not scanned yet", p));
        };
        col = col.child(self.board_header(folder, board, p, cx));
        let columns = visible_columns(&folder.folder, board, filters);
        let selector = format!("board-columns:{}", folder.folder.display());
        let id = SharedString::from(selector.clone());
        let mut row = div()
            .id(id)
            .debug_selector(move || selector)
            .overflow_x_scroll()
            .pb(px(4.))
            .flex()
            .items_start()
            .gap(px(10.));
        for (category, checks) in &columns {
            row = row.child(self.column(&folder.folder, *category, checks, p, cx));
        }
        col.child(row)
    }

    /// The line above a board: name, summary and the scanned-file
    /// disclosure; then, when open, every scanned path.
    pub(super) fn board_header(
        &self,
        folder: &FolderBoard,
        board: &CheckBoard,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let selector = format!("board-files:{}", folder.folder.display());
        let id = SharedString::from(selector.clone());
        let open = self.files_open.contains(&folder.folder);
        let repo = folder.folder.clone();
        let toggle =
            cx.listener(move |view, _: &ClickEvent, _, cx| view.toggle_files(repo.clone(), cx));
        let row = div()
            .mb(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                text(base_name(&folder.folder))
                    .t_body_strong()
                    .text_color(p.ink),
            )
            .child(
                text(summary_line(&board.summary))
                    .t_small()
                    .text_color(p.ink_faint),
            )
            .child(div().flex_1())
            .child(
                div().debug_selector(move || selector).child(
                    Button::new(id)
                        .ghost()
                        .small()
                        .label(files_label(board.scanned.len()))
                        .on_click(toggle),
                ),
            );
        let mut header = div().flex().flex_col().child(row);
        if open {
            header = header.child(files_list(&folder.folder, board, p));
        }
        header
    }

    /// One column: its heading, count and the way to keep only it, then a
    /// card per check.
    pub(super) fn column(
        &self,
        repo: &Path,
        category: Category,
        checks: &[&Check],
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let title = category_title(category);
        let selector = format!("column:{}:{title}", repo.display());
        let heading_selector = format!("column-heading:{}:{title}", repo.display());
        let chosen = self.category == Some(category);
        let choose = self.category_click(category, cx);
        let hover = p.surface_raised;
        let heading_key = format!("column-heading:{}:{title}", repo.display());
        let heading = div()
            .id(SharedString::from(heading_selector.clone()))
            .debug_selector(move || heading_selector)
            .px(px(4.))
            .pt(px(2.))
            .flex()
            .justify_between()
            .t_caption()
            .text_color(p.ink_muted)
            .hover(move |s| s.bg(hover))
            .child(text(title))
            .child(
                div()
                    .text_color(p.ink_faint)
                    .child(checks.len().to_string()),
            );
        div()
            .debug_selector(move || selector)
            .flex_1()
            .flex_shrink_0()
            .min_w(px(COLUMN_MIN_WIDTH))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .bg(p.surface)
            .border_1()
            .border_color(if chosen { p.line_strong } else { p.line })
            .rounded(px(RADIUS_LG))
            .child(interactive(
                heading,
                self.focus.get(&heading_key),
                format!("{title} column"),
                choose,
                move |s| s.bg(hover),
            ))
            .children(checks.iter().map(|check| self.card(repo, check, p, cx)))
    }

    /// One check: its name, command and trigger badges, where it was seen
    /// and what it does; clicking it selects it and opens the detail panel.
    pub(super) fn card(
        &self,
        repo: &Path,
        check: &Check,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let key = check_key(repo, check);
        let selected = self.selection == Selection::Check(key.clone());
        let dimmed = self.selected_check().is_some_and(|chosen| chosen != &key);
        let selector = card_selector(&key);
        let id = SharedString::from(selector.clone());
        let click = self.check_click(key.clone(), cx);
        let (border, hover, focus) = (
            if selected { p.ink_muted } else { p.line },
            p.surface_raised,
            p.focus,
        );
        let summary = source_summary(check);
        let card = div()
            .id(id)
            .debug_selector(move || selector)
            .px(px(11.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .bg(p.bg)
            .border_1()
            .border_color(border)
            .rounded(px(RADIUS_MD))
            .when(dimmed, |card_el| card_el.opacity(0.55))
            .hover(move |s| s.bg(hover))
            .child(text(check.name.clone()).t_body_strong().text_color(p.ink))
            .child(
                text(check.command.clone())
                    .t_code_sm()
                    .text_color(p.ink_muted),
            )
            .child(badges(&check.triggers, p))
            .when(!summary.is_empty(), |card_el| {
                card_el.child(text(summary).t_code_sm().text_color(p.ink_faint))
            })
            .when(!check.what.is_empty(), |card_el| {
                card_el.child(
                    text(check.what.clone())
                        .t_prose_sm()
                        .text_color(p.ink_muted),
                )
            });
        interactive(
            card,
            self.focus.get(&card_selector(&check_key(repo, check))),
            format!("{}: {}", check.name, check.command),
            click,
            move |s| s.border_color(focus),
        )
    }
}

/// The list of every file a board was built from, as the board header's
/// disclosure opens it.
pub(super) fn files_list(folder: &Path, board: &CheckBoard, p: &Palette) -> Div {
    let selector = format!("board-files-list:{}", folder.display());
    div()
        .debug_selector(move || selector)
        .mb(px(10.))
        .px(px(10.))
        .py(px(6.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .bg(p.surface)
        .border_1()
        .border_color(p.line)
        .rounded(px(RADIUS_SM))
        .children(board.scanned.iter().map(|path| {
            text(path.display().to_string())
                .t_code_sm()
                .text_color(p.ink_muted)
        }))
}

/// A check's trigger badges, in [`TRIGGERS`] order.
pub(super) fn badges(triggers: &BTreeSet<Trigger>, p: &Palette) -> Div {
    div().flex().flex_wrap().gap(px(4.)).children(
        TRIGGERS
            .iter()
            .filter(|trigger| triggers.contains(trigger))
            .map(|trigger| badge(*trigger, p)),
    )
}

/// One trigger badge: a neutral outline, so nothing reads as a warning.
pub(super) fn badge(trigger: Trigger, p: &Palette) -> Div {
    div()
        .px(px(5.))
        .py(px(1.))
        .border_1()
        .border_color(p.line_strong)
        .rounded(px(RADIUS_XS))
        .bg(p.surface_raised)
        .text_color(p.ink_muted)
        .t_caption()
        .child(text(trigger_label(trigger)))
}
