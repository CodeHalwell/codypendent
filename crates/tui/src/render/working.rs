//! Responsive run layouts. All views share the same scrollback, selection and input.
use super::*;
use crate::remote_ui::sanitize_terminal_text;

pub(super) fn draw(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let Some(run) = state.selected_run() else {
        return render_conversation(frame, area, state, theme);
    };
    let layout = state.run_layout;
    let mut colors = *theme;
    if *theme == Theme::dark() || *theme == Theme::light() {
        colors.focus.active = match layout {
            RunLayout::Workbench => theme.status.success,
            RunLayout::Patch => theme.syntax.keyword,
            RunLayout::Timeline => theme.status.info,
            RunLayout::Console => theme.syntax.string,
            RunLayout::Studio => theme.status.running,
            _ => theme.focus.active,
        };
    }
    let theme = &colors;
    let mut body = area;
    if matches!(
        layout,
        RunLayout::Workbench | RunLayout::Console | RunLayout::Studio
    ) && area.width >= 92
        && area.height >= 12
    {
        let width = (area.width / 3).clamp(29, 46);
        body.width -= width;
        let rail = Rect::new(body.right(), area.y, width, area.height);
        if layout == RunLayout::Console {
            panels::console(frame, rail, state, theme);
        } else {
            panels::sidebar(frame, rail, state, theme);
        }
    }
    let top = match layout {
        RunLayout::Console if body.width >= 44 && body.height >= 12 => {
            let area = Rect { height: 1, ..body };
            let heading = Line::from(vec![
                Span::styled("   TOOL LOG     ", theme.heading()),
                Span::styled("Time    Activity / result", theme.secondary()),
            ]);
            frame.render_widget(Paragraph::new(heading).style(theme.panel_style()), area);
            1
        }
        RunLayout::Pulse if body.width >= 60 && body.height >= 16 => {
            let h = (body.height / 3).clamp(8, 12);
            panels::pulse(frame, Rect { height: h, ..body }, state, theme);
            h
        }
        // After completion the diff lives beside the answer, freeing the
        // entire conversation pane for the result and review controls.
        RunLayout::Studio if run.state == RunState::Completed => 0,
        RunLayout::Patch | RunLayout::Studio
            if body.height >= 15 && body.width >= 48 && run.follow =>
        {
            let h = if layout == RunLayout::Patch {
                (body.height / 2).min(20)
            } else {
                (body.height / 3).min(7)
            };
            preview(frame, Rect { height: h, ..body }, state, run, theme)
        }
        _ => 0,
    };
    body.y += top;
    body.height -= top;
    render_conversation(frame, body, state, theme);
}

fn preview(frame: &mut Frame, area: Rect, state: &AppState, run: &RunView, theme: &Theme) -> u16 {
    let pane = area.inner(Margin::new((area.width.saturating_sub(118) / 2).max(2), 0));
    let mut rows = Vec::new();
    let w = usize::from(pane.width.saturating_sub(4));
    let latest = run
        .transcript
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, e)| match e {
            TranscriptEntry::Patch(patch) => Some((index, patch)),
            _ => None,
        });
    let mut height = pane.height;
    if let Some((entry, patch)) = latest {
        // Give the whole pane back to interactive hunk review.
        if patch.expanded {
            return 0;
        }
        let mut heading = Vec::new();
        patch_lines(patch, theme, false, &mut heading);
        let mut title = heading.remove(0);
        title
            .spans
            .insert(0, Span::styled("  DIFF   ", theme.heading()));
        rows.push(title);
        if patch.preview.is_empty() {
            rows.push(Line::styled(
                "  No inline preview available",
                theme.secondary(),
            ));
            height = 3;
        } else {
            let cap = usize::from(height.saturating_sub(2));
            let mut lines = patch.preview.lines().peekable();
            // Skip git metadata when possible so a small pane always shows actual code.
            while lines.peek().is_some_and(|s| {
                s.starts_with("diff --git ")
                    || s.starts_with("index ")
                    || s.starts_with("--- ")
                    || s.starts_with("+++ ")
            }) {
                lines.next();
            }
            if state.run_layout == RunLayout::Studio {
                if let Some(offset) = lines.clone().position(|s| s.starts_with(['+', '-'])) {
                    for _ in 0..offset {
                        lines.next();
                    }
                }
            }
            for line in lines.take(cap) {
                let style = diff_style(line, theme);
                let content =
                    truncate_display_width(&sanitize_terminal_text(line).replace('\t', "    "), w);
                rows.push(Line::raw(format!("  {content}")).style(style));
            }
            height = height.min(rows.len() as u16 + 1);
        }
        state.register_hit(
            Rect {
                height: height - 1,
                ..pane
            },
            Action::ActivateFold {
                run: state.selected_run,
                entry,
            },
        );
    } else if state.run_layout == RunLayout::Studio {
        return 0;
    } else {
        let tool = run.transcript.iter().rev().find_map(|entry| match entry {
            TranscriptEntry::Tool(card) => Some(activity::compact_tool(card, w.saturating_sub(10))),
            _ => None,
        });
        rows.push(Line::from(vec![
            Span::styled("  DIFF   ", theme.heading()),
            Span::styled("Waiting for the first patch", theme.secondary()),
        ]));
        if let Some(label) = tool {
            rows.push(Line::styled(
                format!("  Last tool   {label}"),
                theme.secondary(),
            ));
        }
        height = rows.len() as u16 + 1;
    }
    frame.render_widget(
        Paragraph::new(rows).style(theme.panel_style()),
        Rect {
            height: height - 1,
            ..pane
        },
    );
    height
}

pub(super) fn clock(run: &RunView, idx: usize, theme: &Theme) -> Span<'static> {
    let at = run.entry_time(idx).zip(run.entry_time(0)).map_or_else(
        || "--:--".to_owned(),
        |(at, start)| {
            let sec = (at - start).num_seconds().max(0);
            format!("{:02}:{:02}", sec / 60, sec % 60)
        },
    );
    Span::styled(
        format!("{at}  │  "),
        Style::default().fg(theme.focus.active),
    )
}

pub(super) fn activity_heading(
    run: &RunView,
    item: activity::Item,
    current: Option<usize>,
    selected: bool,
    view: TranscriptView<'_>,
    recap: bool,
) -> Line<'static> {
    let theme = view.theme;
    let range = item.index..item.index + item.count;
    let open = run.groups.open.contains(&item.index)
        || current.is_some_and(|i| !run.groups.on_header && range.contains(&i));
    let entries = &run.transcript[range];
    if recap {
        let (mut calls, mut failed, mut unknown) = (0, 0, 0);
        for entry in entries {
            if let TranscriptEntry::Tool(card) = entry {
                calls += 1;
                match card.outcome {
                    Some(codypendent_protocol::ToolOutcome::Succeeded) => {}
                    Some(codypendent_protocol::ToolOutcome::Failed { .. }) => failed += 1,
                    _ => unknown += 1,
                }
            }
        }
        let title = if open {
            "▾  Work log"
        } else {
            "▸  Work log"
        };
        let style = if selected {
            theme.selection_style()
        } else {
            theme.heading()
        };
        let mut line = Line::from(vec![
            Span::styled(title, style),
            Span::styled(format!("   {calls} actions"), theme.secondary()),
        ]);
        if failed > 0 {
            line.spans.push(Span::styled(
                format!("  ·  {failed} failed"),
                theme.status.error,
            ));
        }
        if unknown > 0 {
            line.spans.push(Span::styled(
                format!("  ·  {unknown} unknown"),
                theme.status.warning,
            ));
        }
        let hint = if selected {
            "   Alt-Enter"
        } else if open {
            "   Hide details"
        } else {
            "   Show details"
        };
        if line.width() + hint.len() <= usize::from(view.inner_width) {
            line.spans.push(Span::styled(hint, theme.focus.active));
        }
        return line;
    }
    let label = activity::summary(entries);
    let mut spans = Vec::new();
    if view.layout == RunLayout::Timeline {
        spans.push(clock(run, item.index, theme));
    }
    let marker = if open { "▾" } else { "▸" };
    spans.push(Span::styled(
        format!("{marker}  Activity   "),
        if selected {
            theme.selection_style()
        } else {
            theme.secondary()
        },
    ));
    spans.push(Span::styled(label, theme.secondary()));
    if selected {
        spans.push(Span::styled(
            "   Alt-Enter",
            Style::default().fg(theme.focus.active),
        ));
    }
    Line::from(spans)
}

pub(super) fn style_entry<'a>(
    rows: &mut [Line<'a>],
    run: &RunView,
    idx: usize,
    selected: bool,
    view: TranscriptView<'_>,
) {
    let Some(head) = rows.first_mut() else { return };
    let theme = view.theme;
    let entry = &run.transcript[idx];
    if matches!(entry, TranscriptEntry::User { .. }) && view.layout == RunLayout::Timeline {
        head.spans.insert(0, clock(run, idx, theme));
    }
    if let TranscriptEntry::Patch(patch) = entry {
        if !patch.expanded
            && run.state == RunState::Completed
            && matches!(view.layout, RunLayout::Workbench | RunLayout::Studio)
        {
            let action = if selected {
                "▸  Review diff  Alt-Enter"
            } else {
                "▸  Review diff"
            };
            let style = if selected {
                theme.selection_style()
            } else {
                theme.heading()
            };
            let target = match patch.files.as_slice() {
                [name] => format!(
                    "   {}",
                    truncate_display_width(
                        &sanitize_terminal_text(name),
                        usize::from(view.inner_width).saturating_sub(34).max(12)
                    )
                ),
                [] => String::new(),
                files => format!("   {} files", files.len()),
            };
            head.spans = vec![
                Span::styled(action, style),
                Span::styled(target, theme.secondary()),
            ];
            for (n, sign, color) in [
                (patch.additions, "+", theme.status.success),
                (patch.deletions, "−", theme.status.error),
            ] {
                if n > 0 {
                    head.spans.push(Span::styled(format!("  {sign}{n}"), color));
                }
            }
        }
    }
    if let TranscriptEntry::Tool(card) = entry {
        let acp = card.tool.starts_with("acp:") || card.tool.starts_with("toolu_");
        if !card.expanded && (acp || view.layout == RunLayout::Console) {
            if let Some(mark) = head.spans.pop() {
                let width = usize::from(view.inner_width).saturating_sub(
                    mark.width()
                        + 9
                        + usize::from(matches!(
                            view.layout,
                            RunLayout::Timeline | RunLayout::Console
                        )) * 10,
                );
                let label = activity::compact_tool(card, width.max(10));
                let style = if selected {
                    theme.selection_style()
                } else if card.status == ToolStatus::Completed {
                    theme.secondary()
                } else {
                    Style::default().fg(theme.agent.tool)
                };
                let icon = if acp && card.status == ToolStatus::Running {
                    spinner_frame(view.tick).to_string()
                } else {
                    "▸".to_owned()
                };
                head.spans = vec![Span::styled(format!("{icon}  {label}  "), style), mark];
            }
        }
    }
    if matches!(
        entry,
        TranscriptEntry::Tool(_) | TranscriptEntry::Patch(_) | TranscriptEntry::Reasoning { .. }
    ) && matches!(view.layout, RunLayout::Timeline | RunLayout::Console)
    {
        head.spans.insert(0, clock(run, idx, theme));
    }
}
