use super::{
    composer_at, composer_box_height, mode_label, model_selection_label, register_chip_hits,
    render_status_line, subagent_counts, truncate_display_width, Action, AppState, Chip, Frame,
    LayoutMode, Line, Link, Rect, Span, Style, Theme,
};
use crate::{remote_ui::sanitize_terminal_text, splash::home_brand, state::InputMode};
use ratatui::widgets::Paragraph;

pub(super) fn available(state: &AppState, area: Rect) -> bool {
    area.width >= 30
        && area.height >= 13
        && state.layout == LayoutMode::Chat
        && state.runs.is_empty()
        && state.has_runnable_models()
        && state.input_mode() == InputMode::Composer
        && !state.session_closed
        && state.pending_run_start.is_none()
        && state.pending_prompts.is_empty()
        && subagent_counts(state) == (0, 0)
        && state.remote_ui.mounted_documents().is_empty()
        && state.mention_popup.is_none()
        && state.history_search.is_none()
        && state.transcript_search.is_none()
}

pub(super) fn draw(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    state.transcript_max_scroll.set(0);
    let width = area.width.saturating_sub(4).min(76);
    let x = area.x + (area.width - width) / 2;
    let height = composer_box_height(&state.composer, width);
    let mark = home_brand(width, area.height.saturating_sub(height + 7), theme);
    let head = mark.len() as u16 + 1;
    let show_mark = area.height >= height + head + 6;
    let y = area.y + area.height.saturating_sub(height + 4 + head) / 2;
    let top = if show_mark {
        if matches!(state.overlay, super::Overlay::None) {
            frame.render_widget(Paragraph::new(mark), Rect::new(x, y, width, head));
        }
        y + head
    } else {
        area.y + area.height.saturating_sub(height + 4) / 2
    };
    let prompt = Rect::new(x, top, width, height);
    composer_at(frame, prompt, state, theme, Some("What should we build?"));
    let options = Rect::new(x, prompt.bottom(), width, 1);
    settings(frame, options, state, theme);
    for row in top..options.bottom() {
        frame.render_widget(
            Span::styled(" ", Style::default().bg(theme.focus.active)),
            Rect::new(x, row, 1, 1),
        );
    }
    let hints = Rect::new(area.x, options.bottom() + 1, area.width, 1);
    if hints.y < area.bottom() - 1 {
        shortcuts(frame, hints, state, theme);
    }
    let footer = Rect::new(area.x, area.bottom() - 1, area.width, 1);
    context(frame, footer, state, theme);
}

fn settings(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let mode = mode_label(state.default_mode);
    let model = state
        .pending_model
        .as_ref()
        .map_or("Default model", |id| model_selection_label(&id.0));
    let change = if area.width >= 51 { " ⇧Tab" } else { "" };
    let shortcut = if area.width >= 41 { "  /model" } else { "" };
    let mode_width = mode.len() + change.chars().count();
    let model_width = usize::from(area.width).saturating_sub(mode_width + shortcut.len() + 6);
    let model = truncate_display_width(
        &sanitize_terminal_text(model).replace('\n', " "),
        model_width,
    );
    let mode_area = Rect::new(area.x + 2, area.y, mode_width as u16, 1);
    let label = Span::styled(model, theme.secondary());
    state.register_hit(mode_area, Action::OpenModePicker);
    state.register_hit(
        Rect::new(
            mode_area.right() + 3,
            area.y,
            (label.width() + shortcut.len()) as u16,
            1,
        ),
        Action::OpenModelPicker,
    );
    let row = Line::from(vec![
        Span::raw("  "),
        Span::styled(mode, theme.key()),
        Span::styled(change, theme.muted()),
        Span::styled(" · ", theme.muted()),
        label,
        Span::styled(shortcut, theme.muted()),
    ]);
    frame.render_widget(Paragraph::new(row).style(theme.panel_style()), area);
}

fn context(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    if state.notice.is_some()
        || !state.issues.is_empty()
        || state.voice.recording
        || state.link != Link::Connected
    {
        render_status_line(frame, area, state, theme);
        return;
    }
    let approvals = if state.approval_mode.is_some() || state.approval_mode_pending {
        format!("{} approvals", state.approval_mode_label())
    } else {
        String::new()
    };
    let title = state.session_title.as_deref().unwrap_or("New session");
    let width = usize::from(area.width).saturating_sub(approvals.len() + 8);
    let left = Span::styled(
        truncate_display_width(&sanitize_terminal_text(title).replace('\n', " "), width),
        theme.secondary(),
    );
    let pad = usize::from(area.width).saturating_sub(left.width() + approvals.len() + 6);
    let row = Line::from(vec![
        Span::styled("  ● ", Style::default().fg(theme.status.success)),
        left,
        Span::raw(" ".repeat(pad)),
        Span::styled(approvals, theme.muted()),
    ]);
    frame.render_widget(row, area);
}

fn actions(state: &AppState, width: u16) -> Vec<Chip> {
    if !state.has_runnable_models() {
        return vec![Chip::new(
            "Enter",
            if width >= 20 { "guided setup" } else { "setup" },
            Action::InputSubmit,
        )];
    }
    if !state.composer.is_empty() {
        return vec![
            Chip::new("Enter", "send", Action::InputSubmit),
            Chip::new("⇧Enter", "newline", Action::InsertNewline),
            Chip::new("Esc", "clear", Action::InputCancel),
            Chip::new("Ctrl-P", "commands", Action::OpenPalette),
        ];
    }
    vec![
        Chip::new("/", "Commands", Action::OpenPalette),
        Chip::new("@", "Files", Action::InputChar('@')),
        Chip::new(
            "F2",
            if width < 46 { "IDE" } else { "Workspace" },
            Action::ToggleLayout,
        ),
        Chip::new("/resume", "", Action::OpenSessionPicker),
        Chip::new("?", if width < 51 { "" } else { "Help" }, Action::Help),
    ]
}

pub(super) fn shortcuts(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let chips = actions(state, area.width);
    let mut line = Line::default();
    let mut placed = Vec::new();
    let gap = if area.width >= 66 { "    " } else { "  " };
    for chip in &chips {
        let offset = line.width() + if placed.is_empty() { 0 } else { gap.len() };
        let key = Span::styled(
            chip.key.to_owned(),
            Style::default().fg(theme.status.running),
        );
        let label = if chip.label.is_empty() {
            String::new()
        } else {
            format!(" {}", chip.label)
        };
        let size = key.width() + label.len();
        if offset + size > usize::from(area.width) {
            break;
        }
        if !placed.is_empty() {
            line.push_span(gap);
        }
        line.push_span(key);
        line.push_span(Span::styled(label, theme.secondary()));
        placed.push((offset as u16, size as u16));
    }
    let x = area.x + area.width.saturating_sub(line.width() as u16) / 2;
    register_chip_hits(state, x, area.y, &placed, &chips);
    frame.render_widget(line, Rect::new(x, area.y, area.right() - x, 1));
}
