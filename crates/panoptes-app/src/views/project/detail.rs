//! The detail panel: what the selection holds, and whether the filters
//! still keep it.

use super::*;

impl ProjectPageView {
    /// Whether the filters still keep what the selection points at. A check
    /// the text, category or trigger filters drop, a source whose checks are
    /// all dropped, a trigger no kept check carries, a repository the text
    /// drops and a category no kept check uses are hidden by the filters.
    pub(super) fn selection_kept(
        &self,
        page: &ProjectPage,
        table: &Matrix,
        filters: &Filters,
    ) -> bool {
        match &self.selection {
            Selection::None => true,
            Selection::Check(key) => page
                .boards
                .iter()
                .find(|folder| folder.folder == key.repo)
                .and_then(|folder| folder.board.as_ref())
                .is_some_and(|board| {
                    visible_checks(&key.repo, board, filters)
                        .iter()
                        .any(|check| check.command == key.command)
                }),
            Selection::Source { repo, file } => page
                .boards
                .iter()
                .find(|folder| &folder.folder == repo)
                .and_then(|folder| folder.board.as_ref())
                .is_some_and(|board| {
                    visible_checks(repo, board, filters)
                        .iter()
                        .any(|check| check.sources.iter().any(|source| &source.file == file))
                }),
            // A trigger node belongs to the one repository's graph, so the
            // detail and this check both read that repository's board.
            Selection::Trigger(trigger) => trigger_board(page).is_some_and(|(repo, board)| {
                visible_checks(repo, board, filters)
                    .iter()
                    .any(|check| check.triggers.contains(trigger))
            }),
            Selection::Repository(repo) => table.rows.iter().any(|row| &row.repo == repo),
            Selection::Category(category) => {
                // A category with no kept checks is a legitimate selection:
                // its detail says it holds nothing, rather than claiming the
                // filters hid it.
                filters.category.is_none_or(|kept| kept == *category)
            }
        }
    }

    /// The detail panel's content for the current selection. A repository's
    /// detail comes from the unfiltered rows, so a filter that hides the row
    /// still describes the selection it hid.
    pub(super) fn detail(
        &self,
        page: &ProjectPage,
        table: &Matrix,
        all: &Matrix,
        filters: &Filters,
    ) -> Option<Detail> {
        match &self.selection {
            Selection::None => None,
            Selection::Check(key) => {
                let board = page
                    .boards
                    .iter()
                    .find(|folder| folder.folder == key.repo)?
                    .board
                    .as_ref()?;
                let check = board
                    .columns
                    .iter()
                    .flat_map(|(_, checks)| checks)
                    .find(|check| check.command == key.command)?;
                Some(check_detail(check))
            }
            Selection::Source { repo, file } => {
                let board = page
                    .boards
                    .iter()
                    .find(|folder| &folder.folder == repo)?
                    .board
                    .as_ref()?;
                Some(source_detail(file, &visible_checks(repo, board, filters)))
            }
            Selection::Trigger(trigger) => {
                let (repo, board) = trigger_board(page)?;
                Some(trigger_detail(
                    *trigger,
                    &visible_checks(repo, board, filters),
                ))
            }
            Selection::Repository(repo) => {
                let row = all.rows.iter().find(|row| &row.repo == repo)?;
                Some(repository_detail(row))
            }
            Selection::Category(category) => Some(category_detail(
                *category,
                table.category_matched(*category),
                category_total(&page.boards, *category),
                table.category_repositories(*category),
            )),
        }
    }

    /// What the selection holds: a check's sources and note, a source's
    /// checks, a trigger's checks, or a repository's and category's counts.
    pub(super) fn detail_panel(
        &self,
        detail: Detail,
        hidden: bool,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let close =
            cx.listener(|view, _: &ClickEvent, window, cx| view.clear_selection(window, cx));
        let mut panel = div()
            .debug_selector(|| "project-detail".into())
            .mt(px(18.))
            .p(px(14.))
            .bg(p.surface)
            .border_1()
            .border_color(p.line_strong)
            .rounded(px(RADIUS_LG))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(text(detail.kind).t_caption().text_color(p.ink_faint))
                    .child(text(detail.title.clone()).t_body_strong().text_color(p.ink))
                    .child(div().flex_1())
                    .child(
                        div().debug_selector(|| "detail-close".into()).child(
                            Button::new("detail-close")
                                .ghost()
                                .small()
                                .label("Close")
                                .on_click(close),
                        ),
                    ),
            );
        if hidden {
            panel = panel.child(
                div()
                    .debug_selector(|| "project-detail-hidden".into())
                    .child(text(HIDDEN_SELECTION).t_small().text_color(p.ink_faint)),
            );
        }
        if !detail.subtitle.is_empty() {
            panel = panel.child(
                text(detail.subtitle.clone())
                    .t_code_sm()
                    .text_color(p.ink_muted),
            );
        }
        for (label, value) in &detail.facts {
            if value.is_empty() {
                continue;
            }
            panel = panel.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(78.))
                            .t_caption()
                            .text_color(p.ink_faint)
                            .child(text(*label)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .t_small()
                            .text_color(p.ink_muted)
                            .child(text(value.clone())),
                    ),
            );
        }
        for item in &detail.items {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(text(item.text.clone()).t_code_sm().text_color(p.ink_muted))
                    .when(!item.note.is_empty(), |line| {
                        line.child(text(item.note.clone()).t_prose_sm().text_color(p.ink_faint))
                    }),
            );
        }
        panel
    }
}

/// A graph node's debug selector.
/// The board a trigger selection reads: the one repository the page shows,
/// the only page that draws trigger nodes.
pub(super) fn trigger_board(page: &ProjectPage) -> Option<(&Path, &CheckBoard)> {
    let folder = page.boards.first()?;
    Some((folder.folder.as_path(), folder.board.as_ref()?))
}
