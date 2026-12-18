//! The page's search, the graph or table toggle, the trigger chips and the
//! category banner.

use super::*;

impl ProjectPageView {
    /// The page-wide search, the graph or table toggle, and the "N of M
    /// checks" line with the way back to every check.
    pub(super) fn filter_bar(
        &self,
        filters: &Filters,
        counts: Counts,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div()
            .debug_selector(|| "project-filters".into())
            .mt(px(16.))
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .child(self.search_field(p, window, cx))
            .child(
                div()
                    .debug_selector(|| "project-modes".into())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(MODES.map(|mode| self.mode_chip(mode, p, cx))),
            )
            .child(div().flex_1());
        if filters.is_active() {
            row = row.child(
                div()
                    .debug_selector(|| "project-filter-count".into())
                    .child(
                        text(filtered_line(counts.matched, counts.total))
                            .t_small()
                            .text_color(p.ink_muted),
                    ),
            );
            row = row.child(
                div().debug_selector(|| "filter-clear".into()).child(
                    Button::new("filter-clear")
                        .ghost()
                        .small()
                        .label("Clear filters")
                        .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                            view.clear_filters(window, cx)
                        })),
                ),
            );
        }
        row
    }

    /// The page's text search: the query field and its clear button.
    pub(super) fn search_field(&self, p: &Palette, window: &mut Window, cx: &Context<Self>) -> Div {
        let focused = self.query.read(cx).focus_handle(cx).is_focused(window);
        let typed = !self.query.read(cx).value().is_empty();
        let mut frame = input_frame(
            FieldState {
                focused,
                error: false,
            },
            p,
        )
        .child(
            div()
                .flex_1()
                .child(Input::new(&self.query).appearance(false).t_body()),
        );
        if typed {
            let clear =
                cx.listener(|view, _: &ClickEvent, window, cx| view.clear_query(window, cx));
            frame = frame.child(
                div().debug_selector(|| "search-clear".into()).child(
                    Button::new("search-clear")
                        .ghost()
                        .small()
                        .label("Clear")
                        .on_click(clear),
                ),
            );
        }
        div()
            .debug_selector(|| "project-search".into())
            .w(px(340.))
            .child(frame)
    }

    /// One of the two mode chips: whether the page shows graphs or tables.
    pub(super) fn mode_chip(&self, mode: Mode, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let key = format!("mode-{}", mode_id(mode));
        let selector = key.clone();
        let id = SharedString::from(selector.clone());
        let selected = self.mode == mode;
        // The chosen mode is inverted: ink ground, bone type.
        let (bg, border, ink) = if selected {
            (p.ink, p.ink, p.bg)
        } else {
            (transparent_black(), p.line, p.ink_muted)
        };
        let (hover_border, hover_ink) = (p.line_strong, p.ink);
        let focus = p.focus;
        let choose = self.activate(cx, move |view, _, cx| view.set_mode(mode, cx));
        let chip = div()
            .id(id)
            .debug_selector(move || selector)
            .flex()
            .items_center()
            .h(px(24.))
            .px(px(8.))
            .border_1()
            .border_color(border)
            .rounded(px(RADIUS_SM))
            .bg(bg)
            .text_color(ink)
            .when(!selected, |chip| {
                chip.hover(move |s| s.border_color(hover_border).text_color(hover_ink))
            })
            .child(div().t_small().child(text(mode_label(mode))));
        interactive(
            chip,
            self.focus.get(&key),
            format!("{} view", mode_label(mode)),
            choose,
            move |s| s.border_color(focus),
        )
    }

    /// The page-wide trigger filter: a chip per trigger with how many checks
    /// carry it, and the way back to every trigger.
    pub(super) fn trigger_filter(
        &self,
        page: &ProjectPage,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let mut row = div()
            .debug_selector(|| "project-triggers".into())
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.))
            .child(
                text("TRIGGERS")
                    .mr(px(4.))
                    .t_caption()
                    .text_color(p.ink_faint),
            );
        for (trigger, count) in trigger_counts(&page.boards, &self.filters(cx)) {
            row = row.child(self.chip(trigger, count, p, cx));
        }
        if !self.triggers.is_empty() {
            let clear =
                cx.listener(|view, _: &ClickEvent, window, cx| view.clear_triggers(window, cx));
            row = row.child(
                div().debug_selector(|| "trigger-clear".into()).child(
                    Button::new("trigger-clear")
                        .ghost()
                        .small()
                        .label("Clear")
                        .on_click(clear),
                ),
            );
        }
        row
    }

    /// One trigger's chip: its name, how many checks carry it, and whether
    /// the filter keeps it.
    pub(super) fn chip(
        &self,
        trigger: Trigger,
        count: u32,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let key = format!("trigger-chip-{}", trigger_id(trigger));
        let selector = key.clone();
        let id = SharedString::from(selector.clone());
        let selected = self.triggers.contains(&trigger);
        let (bg, border, ink) = if selected {
            (transparent_black(), p.ink, p.ink)
        } else {
            (transparent_black(), p.line, p.ink_muted)
        };
        let (hover_border, hover_ink) = (p.line_strong, p.ink);
        let focus = p.focus;
        let toggle = self.activate(cx, move |view, _, cx| view.toggle_trigger(trigger, cx));
        let chip = div()
            .id(id)
            .debug_selector(move || selector)
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(24.))
            .px(px(8.))
            .border_1()
            .border_color(border)
            .rounded(px(RADIUS_SM))
            .bg(bg)
            .text_color(ink)
            .hover(move |s| s.border_color(hover_border).text_color(hover_ink))
            .child(div().t_small().child(text(trigger_label(trigger))))
            .child(
                div()
                    .t_caption()
                    .text_color(p.ink_faint)
                    .child(count.to_string()),
            );
        interactive(
            chip,
            self.focus.get(&key),
            format!("{} trigger", trigger_label(trigger)),
            toggle,
            move |s| s.border_color(focus),
        )
    }

    /// "Category: TESTS" and the way back to every category.
    pub(super) fn category_banner(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let Some(category) = self.category else {
            return div();
        };
        let clear = cx.listener(|view, _: &ClickEvent, window, cx| view.clear_category(window, cx));
        div()
            .debug_selector(|| "category-filter".into())
            .mt(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                text(format!("Category: {}", category_title(category)))
                    .t_small()
                    .text_color(p.ink_muted),
            )
            .child(
                div().debug_selector(|| "category-clear".into()).child(
                    Button::new("category-clear")
                        .ghost()
                        .small()
                        .label("Clear")
                        .on_click(clear),
                ),
            )
    }
}
