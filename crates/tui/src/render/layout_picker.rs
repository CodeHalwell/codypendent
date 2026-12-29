use super::{
    centered_modal, first_visible_row, modal_rows, modal_surface, render_modal_search,
    truncate_display_width,
};
use crate::{Action, AppState, RunLayout, Theme};
use ratatui::{
    layout::Rect,
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};

pub(super) fn render(
    frame: &mut Frame,
    area: Rect,
    state: &AppState,
    theme: &Theme,
    query: &str,
    selected: usize,
) {
    let choices = RunLayout::matching(query);
    let inner = modal_surface(
        frame,
        centered_modal(area, 70, 13),
        "Run layout  ·  /layout",
        state,
        theme,
    );
    let [search, list, hint] = modal_rows(inner, 1, 1);
    render_modal_search(frame, search, query, theme);
    if choices.is_empty() {
        frame.render_widget(
            Paragraph::new(" No matching layout").style(theme.overlay_style()),
            list,
        );
    }
    let first = first_visible_row(selected, choices.len(), usize::from(list.height).max(1));
    for ((i, layout), target) in choices.into_iter().enumerate().skip(first).zip(list.rows()) {
        let focused = i == selected;
        let active = if layout == state.run_layout {
            "●"
        } else {
            " "
        };
        let mut row = vec![Span::styled(
            format!("{active} {:02} {:<10}", layout.index() + 1, layout.name()),
            theme.selection_aware_text_style(focused, theme.text.primary),
        )];
        if list.width >= 32 {
            row.push(Span::styled(
                truncate_display_width(layout.summary(), usize::from(list.width) - 16),
                theme.selection_aware_text_style(focused, theme.text.muted),
            ));
        }
        let style = if focused {
            theme.selection_style()
        } else {
            theme.overlay_style()
        };
        frame.render_widget(Paragraph::new(Line::from(row)).style(style), target);
        state.register_hit(target, Action::ActivateRow(i));
    }
    let keys = if hint.width >= 48 {
        " ↑↓ select   1–7 filter   Enter use   Esc close"
    } else {
        " ↑↓   Enter   Esc"
    };
    frame.render_widget(Paragraph::new(keys).style(theme.overlay_style()), hint);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reduce;
    use ratatui::{backend::TestBackend, Terminal};

    #[test]
    fn run_layout_rows_are_readable_and_clickable_after_scrolling() {
        for (width, height) in [(20, 10), (80, 24)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut state = AppState::new();
            reduce(&mut state, Action::OpenRunLayoutPicker);
            reduce(&mut state, Action::SelectFirst);
            for (i, layout) in RunLayout::ALL.into_iter().enumerate() {
                terminal
                    .draw(|f| crate::render(f, &state, &Theme::dark()))
                    .unwrap();
                let hits = state.hit_map.borrow();
                let (target, action) = hits
                    .iter()
                    .rev()
                    .find(|(_, action)| action == &Action::ActivateRow(i))
                    .expect("highlighted layout has a hit target");
                let text = (target.x..target.right())
                    .map(|x| terminal.backend().buffer()[(x, target.y)].symbol())
                    .collect::<String>();
                assert!(text.contains(layout.name()), "{width} columns: {text}");
                assert_eq!(
                    crate::input::hit_test(&hits, target.x, target.y),
                    Some(action.clone())
                );
                drop(hits);
                reduce(&mut state, Action::SelectNext);
            }
        }
    }
}
