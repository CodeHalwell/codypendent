//! Read-only projections of the selected run. Tool outcomes are command
//! outcomes, never a count of individual tests or a prediction of work left.
use super::{
    run_state_color, run_state_dot, run_state_label, spinner_frame, truncate_display_width,
};
use crate::remote_ui::sanitize_terminal_text;
use crate::state::{
    activity::{compact_tool, is_check, parts},
    AppState, PatchSummary, RunActivity, RunView, ToolCard, ToolOutputPreview, ToolStatus,
    TranscriptEntry,
};
use crate::theme::Theme;
use codypendent_protocol::{RunState, ToolOutcome};
use ratatui::{
    layout::{Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame,
};

const WINDOW: usize = 96;

fn clean(text: &str, width: usize) -> String {
    let bounded = &text[..text.floor_char_boundary(text.len().min(512))];
    let text = sanitize_terminal_text(bounded);
    truncate_display_width(text.lines().next().unwrap_or_default().trim(), width)
}

fn bold(color: Color) -> Style {
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

fn ends(width: usize, left: Span<'static>, right: Line<'static>) -> Line<'static> {
    let space = width.saturating_sub(left.width() + right.width());
    let mut line = Line::from(vec![left, Span::raw(" ".repeat(space))]);
    line.spans.extend(right.spans);
    line
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Done,
    Failed,
    Active,
    Waiting,
    Unknown,
}

impl Mark {
    fn color(self, theme: &Theme) -> Color {
        match self {
            Self::Done => theme.status.success,
            Self::Failed => theme.status.error,
            Self::Active => theme.focus.active,
            Self::Waiting | Self::Unknown => theme.text.muted,
        }
    }

    fn icon(self, tick: u64) -> char {
        match self {
            Self::Done => '✓',
            Self::Failed => '✗',
            Self::Active => spinner_frame(tick),
            Self::Waiting => '○',
            Self::Unknown => '?',
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::Done => "OK",
            Self::Failed => "FAIL",
            Self::Active => "RUN",
            Self::Waiting => "WAIT",
            Self::Unknown => "—",
        }
    }
}

struct Recent<'a> {
    run: &'a RunView,
    calls: Vec<&'a ToolCard>,
    checks: Vec<&'a ToolCard>,
    edits: Vec<&'a ToolCard>,
    patch: Option<&'a PatchSummary>,
}

impl<'a> Recent<'a> {
    fn new(run: &'a RunView) -> Self {
        let mut recent = Self {
            run,
            calls: vec![],
            checks: vec![],
            edits: vec![],
            patch: None,
        };
        for entry in &run.transcript[run.transcript.len().saturating_sub(WINDOW)..] {
            match entry {
                TranscriptEntry::Tool(card) => {
                    recent.calls.push(card);
                    if is_check(card) {
                        recent.checks.push(card);
                    }
                    if matches!(
                        parts(card).0,
                        "Edit File"
                            | "Write File"
                            | "Edit"
                            | "Write"
                            | "workspace.write_file"
                            | "workspace.edit_file"
                    ) {
                        recent.edits.push(card);
                    }
                }
                TranscriptEntry::Patch(patch) => recent.patch = Some(patch),
                _ => {}
            }
        }
        recent
    }

    fn mark(&self, card: &ToolCard) -> Mark {
        match card.status {
            ToolStatus::Completed => match card.outcome {
                Some(ToolOutcome::Succeeded) => Mark::Done,
                Some(ToolOutcome::Failed { .. }) => Mark::Failed,
                _ => Mark::Unknown,
            },
            _ if matches!(
                self.run.state,
                RunState::Completed | RunState::Cancelled | RunState::Failed
            ) =>
            {
                Mark::Unknown
            }
            ToolStatus::Running if self.run.state == RunState::Running => Mark::Active,
            _ => Mark::Waiting,
        }
    }

    // The selected run may be replayed or paused. Show the interval between
    // observed events, never the time since a historical event and wall now.
    fn clock(&self) -> String {
        let Some(end) = self.run.entry_times.last() else {
            return String::new();
        };
        if !matches!(
            self.run.transcript.first(),
            Some(TranscriptEntry::User { .. })
        ) {
            return String::new();
        }
        let seconds = (*end - self.run.entry_times[0]).num_seconds();
        if seconds <= 0 {
            return String::new();
        }
        if seconds >= 3600 {
            format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60)
        } else {
            format!("{}m {:02}s", seconds / 60, seconds % 60)
        }
    }

    fn metadata(&self, space: usize, theme: &Theme) -> Line<'static> {
        let clock = self.clock();
        let mut line = Line::default();
        let available = space.saturating_sub(clock.len() + 2);
        if let Some(model) = self.run.model.as_ref().filter(|_| available >= 8) {
            let name = clean(&super::agent_label(&model.0), available);
            line.spans.push(Span::styled(name, theme.muted()));
            if !clock.is_empty() {
                line.spans.push(Span::raw("  "));
            }
        }
        line.spans.push(Span::styled(clock, theme.secondary()));
        line
    }

    fn status(&self) -> &'static str {
        match self.run.state {
            RunState::Running => match &self.run.activity {
                RunActivity::Thinking => "Thinking",
                RunActivity::Streaming => "Writing",
                RunActivity::Retrying { .. } => "Retrying",
                RunActivity::RunningTool(_)
                    if self.checks.iter().any(|c| self.mark(c) == Mark::Active) =>
                {
                    "Running checks"
                }
                _ => "Working",
            },
            RunState::WaitingForApproval => "Needs approval",
            RunState::WaitingForUserInput => "Needs input",
            other => run_state_label(other),
        }
    }

    fn series(&self) -> (&'static str, &[&'a ToolCard]) {
        if self.checks.is_empty() {
            ("TOOLS", &self.calls)
        } else {
            ("CHECKS", &self.checks)
        }
    }

    fn progress(&self, width: usize, theme: &Theme, segmented: bool) -> [Line<'static>; 3] {
        let (name, cards) = self.series();
        let title = if self.run.transcript.len() > WINDOW {
            format!("RECENT {name}")
        } else {
            name.to_owned()
        };
        let mut bar = Line::default();
        let mut caption = Line::default();
        let mut finished = 0usize;
        let total = cards.len();
        if total > 0 {
            let marks: Vec<_> = cards.iter().map(|c| self.mark(c)).collect();
            // Give every outcome present at least one cell, even a lone failure.
            let groups: Vec<_> = [
                Mark::Done,
                Mark::Failed,
                Mark::Unknown,
                Mark::Active,
                Mark::Waiting,
            ]
            .into_iter()
            .map(|mark| (mark, marks.iter().filter(|&&m| m == mark).count()))
            .filter(|(_, count)| *count > 0)
            .collect();
            let cells = if segmented {
                total.min(width / 2)
            } else {
                width
            };
            let step = if segmented { (width + 1) / cells } else { 1 };
            let mut unit = "━".repeat(step - usize::from(segmented));
            if segmented {
                unit.push(' ');
            }
            let space = if groups.len() > 3 { " " } else { " · " };
            let mut used = 0usize;
            for &(mark, count) in &groups {
                if matches!(mark, Mark::Done | Mark::Failed) {
                    finished += count;
                }
                let color = mark.color(theme);
                let slots = 1 + (used + count) * cells.saturating_sub(groups.len()) / total
                    - used * cells.saturating_sub(groups.len()) / total;
                let mut band = unit.repeat(slots);
                if segmented && used + count == total {
                    band.pop();
                }
                bar.spans.push(Span::styled(band, color));
                used += count;
                if !caption.spans.is_empty() {
                    caption.spans.push(Span::styled(space, theme.muted()));
                }
                let label = if groups.len() > 2 {
                    format!("{} {count}", mark.icon(0))
                } else {
                    let word = match mark {
                        Mark::Done if name == "CHECKS" => "succeeded",
                        Mark::Done => "done",
                        Mark::Failed => "failed",
                        Mark::Unknown => "unknown",
                        Mark::Active => "running",
                        Mark::Waiting => "waiting",
                    };
                    format!("{count} {word}")
                };
                caption.spans.push(Span::styled(label, color));
            }
        } else {
            bar = rule(width, theme);
            caption = Line::styled("No recent tool calls", theme.muted());
        }
        let right = if total == 0 {
            String::new()
        } else {
            format!("{finished} / {total}")
        };
        [
            ends(
                width,
                Span::styled(title, bold(theme.text.secondary)),
                Line::styled(right, theme.heading()),
            ),
            bar,
            caption,
        ]
    }
}

// Only explicit checklists in public assistant messages qualify as a plan.
// Look at a few recent bounded prefixes, never the private reasoning stream.
fn checklist(run: &RunView) -> Vec<(Mark, &str)> {
    run.transcript
        .iter()
        .rev()
        .take(WINDOW)
        .filter_map(|entry| match entry {
            TranscriptEntry::Model { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .take(4)
        .find_map(|text| {
            let steps: Vec<_> = text[..text.floor_char_boundary(text.len().min(4096))]
                .lines()
                .filter_map(|line| {
                    let bullet = line.trim_start().strip_prefix("- ")?;
                    let (mark, title) = bullet.split_once("] ")?;
                    Some((
                        match mark {
                            "[ " => Mark::Waiting,
                            "[x" | "[X" => Mark::Done,
                            _ => return None,
                        },
                        title,
                    ))
                })
                .collect();
            (!steps.is_empty()).then_some(steps)
        })
        .unwrap_or_default()
}

fn step(mark: Mark, label: String, tick: u64, theme: &Theme) -> Line<'static> {
    let color = mark.color(theme);
    let style = match mark {
        Mark::Active | Mark::Failed => bold(color),
        Mark::Waiting => theme.muted(),
        _ => theme.secondary(),
    };
    Line::from(vec![
        Span::styled(format!("{}  ", mark.icon(tick)), bold(color)),
        Span::styled(label, style),
    ])
}

fn rail(frame: &mut Frame, area: Rect, theme: &Theme) -> Rect {
    let block = Block::default()
        .borders(Borders::LEFT)
        .border_style(Style::default().fg(theme.surface.border))
        .style(theme.overlay_style());
    let inner = block
        .inner(area)
        .inner(Margin::new(if area.width >= 36 { 3 } else { 2 }, 1));
    frame.render_widget(block, area);
    inner
}

fn rule(width: usize, theme: &Theme) -> Line<'static> {
    Line::styled("─".repeat(width), Style::default().fg(theme.surface.border))
}

fn changes(
    recent: &Recent<'_>,
    width: usize,
    slots: usize,
    tick: u64,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let heading = bold(theme.text.secondary);
    if let Some(patch) = recent.patch {
        let stats = Line::from(vec![
            Span::styled(format!("+{}", patch.additions), bold(theme.status.success)),
            Span::styled(format!("  −{}", patch.deletions), bold(theme.status.error)),
        ]);
        let mut lines = vec![ends(width, Span::styled("CHANGES", heading), stats)];
        if patch.files.is_empty() {
            lines.push(Line::styled("File list unavailable", theme.muted()));
        }
        let count = patch.files.len();
        let visible = if count > slots && slots > 1 {
            slots - 1
        } else {
            slots
        };
        for file in patch.files.iter().take(visible) {
            let name = file
                .rmatch_indices('/')
                .nth(1)
                .map_or(file.as_str(), |(i, _)| &file[i + 1..]);
            let extra = if slots == 1 && count > 1 {
                format!("+{} more", count - 1)
            } else {
                String::new()
            };
            lines.push(ends(
                width,
                Span::styled(
                    clean(name, width.saturating_sub(extra.len() + 1)),
                    theme.secondary(),
                ),
                Line::styled(extra, theme.muted()),
            ));
        }
        if count > slots && slots > 1 {
            lines.push(Line::styled(
                format!("+{} more files", count - visible),
                theme.muted(),
            ));
        }
        lines
    } else if recent.edits.is_empty() {
        vec![
            Line::styled("CHANGES", heading),
            Line::styled("No recent patch", theme.muted()),
        ]
    } else {
        let mut lines = vec![Line::styled("RECENT EDITS", heading)];
        for call in &recent.edits[recent.edits.len().saturating_sub(slots)..] {
            lines.push(step(
                recent.mark(call),
                compact_tool(call, width.saturating_sub(3)),
                tick,
                theme,
            ));
        }
        lines
    }
}

/// Give outcomes and changed files their own rows. The compact layout below
/// keeps the same information when we only have room for the totals.
fn session_panel(
    frame: &mut Frame,
    inner: Rect,
    state: &AppState,
    theme: &Theme,
    recent: &Recent<'_>,
    plan: &[(Mark, &str)],
) {
    let (width, height) = (usize::from(inner.width), usize::from(inner.height));
    let run = recent.run;
    let finished = matches!(
        run.state,
        RunState::Completed | RunState::Cancelled | RunState::Failed
    );
    let mut lines = vec![
        Line::styled(
            format!("{}  {}", run_state_dot(run.state), recent.status()),
            bold(run_state_color(run.state, theme)),
        ),
        recent.metadata(width, theme),
        Line::default(),
    ];
    // Prioritise the current step while running. After a run, the command
    // outcomes below replace the activity feed. Keep explicit plans visible.
    let slots = ((height - 12) / 3).clamp(2, 6);
    if !plan.is_empty() {
        let done = plan.iter().filter(|(mark, _)| *mark == Mark::Done).count();
        let first = plan
            .iter()
            .position(|(mark, _)| *mark != Mark::Done)
            .unwrap_or(plan.len());
        let start = first
            .saturating_sub(1)
            .min(plan.len().saturating_sub(slots));
        lines.push(ends(
            width,
            Span::styled("PLAN", theme.heading()),
            Line::styled(format!("{done} / {}", plan.len()), theme.secondary()),
        ));
        for &(mark, title) in plan.iter().skip(start).take(slots) {
            lines.push(step(mark, clean(title, width - 3), state.tick, theme));
        }
        lines.push(Line::default());
    } else if !finished && !recent.calls.is_empty() {
        lines.push(Line::styled("ACTIVITY", theme.heading()));
        for card in &recent.calls[recent.calls.len().saturating_sub(slots.min(4))..] {
            lines.push(step(
                recent.mark(card),
                compact_tool(card, width - 3),
                state.tick,
                theme,
            ));
        }
        lines.push(Line::default());
    }
    let (kind, calls) = recent.series();
    let show_commands = finished || !recent.checks.is_empty();
    let command_slots = if show_commands {
        calls.len().min(slots)
    } else {
        0
    };
    let file_slots = height
        .saturating_sub(lines.len() + command_slots + 8)
        .clamp(1, 18);
    lines.push(rule(width, theme));
    let start = lines.len();
    lines.extend(changes(recent, width, file_slots, state.tick, theme));
    if let Some(patch) = recent.patch {
        if let Some(index) = run
            .transcript
            .iter()
            .rposition(|e| matches!(e, TranscriptEntry::Patch(_)))
        {
            let hint = if patch.expanded {
                "▾  Close diff"
            } else {
                "▸  Review diff"
            };
            lines.push(Line::styled(hint, theme.focus.active));
            state.register_hit(
                Rect::new(
                    inner.x,
                    inner.y + start as u16,
                    inner.width,
                    (lines.len() - start) as u16,
                ),
                crate::action::Action::ActivateFold {
                    run: state.selected_run,
                    entry: index,
                },
            );
        }
    }
    lines.push(Line::default());
    lines.push(rule(width, theme));
    let title = if run.transcript.len() > WINDOW {
        format!("RECENT {kind}")
    } else {
        kind.to_owned()
    };
    let count = match calls.len() {
        0 => String::new(),
        1 if kind == "TOOLS" => "1 action".to_owned(),
        n if kind == "TOOLS" => format!("{n} actions"),
        1 => "1 command".to_owned(),
        n => format!("{n} commands"),
    };
    lines.push(ends(
        width,
        Span::styled(title, theme.heading()),
        Line::styled(count, theme.secondary()),
    ));
    // The denominator is attempts, not individual tests or a progress target.
    let [_, _, caption] = recent.progress(width, theme, false);
    lines.push(caption);
    if command_slots > 0 {
        lines.push(Line::default());
        let count = command_slots.min(height.saturating_sub(lines.len()));
        for call in &calls[calls.len() - count..] {
            lines.push(step(
                recent.mark(call),
                compact_tool(call, width - 3),
                state.tick,
                theme,
            ));
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn sidebar(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let inner = rail(frame, area, theme);
    let (width, height) = (usize::from(inner.width), usize::from(inner.height));
    let Some(run) = state.selected_run() else {
        return;
    };
    if height < 10 || width < 18 {
        return;
    }
    let recent = Recent::new(run);
    let plan = checklist(run);
    if height >= 19 {
        return session_panel(frame, inner, state, theme, &recent, &plan);
    }
    let title = if plan.is_empty() { "ACTIVITY" } else { "PLAN" };
    let mut lines = vec![ends(
        width,
        Span::styled(title, bold(theme.text.secondary)),
        recent.metadata(width - title.len() - 2, theme),
    )];
    let change_slots = ((height - 10) / 2 + 1).min(4);
    let slots = (height - 7 - change_slots).min(4);
    let steps: Vec<_> = if !plan.is_empty() {
        let cursor = plan
            .iter()
            .position(|(m, _)| *m != Mark::Done)
            .unwrap_or(plan.len());
        let start = cursor
            .saturating_sub(1)
            .min(plan.len().saturating_sub(slots));
        plan.iter()
            .skip(start)
            .take(slots)
            .map(|&(mark, title)| (mark, clean(title, width - 3)))
            .collect()
    } else {
        recent.calls[recent.calls.len().saturating_sub(slots)..]
            .iter()
            .map(|card| (recent.mark(card), compact_tool(card, width - 3)))
            .collect()
    };
    if height >= 16 {
        lines.push(Line::default());
    }
    if steps.is_empty() {
        lines.push(Line::styled(
            format!("{}  {}", run_state_dot(run.state), recent.status()),
            bold(run_state_color(run.state, theme)),
        ));
        lines.push(Line::styled(
            clean(&run.objective, width),
            theme.secondary(),
        ));
    }
    for (mark, label) in steps {
        lines.push(step(mark, label, state.tick, theme));
    }
    lines.push(rule(width, theme));
    lines.extend(changes(&recent, width, change_slots, state.tick, theme));
    let [header, bar, caption] = recent.progress(width, theme, false);
    lines.resize(height - 4, Line::default());
    lines.push(rule(width, theme));
    lines.push(header);
    lines.extend([bar, caption]);
    frame.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn console(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let inner = rail(frame, area, theme);
    let (width, height) = (usize::from(inner.width), usize::from(inner.height));
    let Some(run) = state.selected_run() else {
        return;
    };
    if height < 10 || width < 18 {
        return;
    }
    let recent = Recent::new(run);
    let (kind, calls) = recent.series();
    let title = if kind == "CHECKS" {
        "CHECK RUNNER"
    } else {
        "TOOL LOG"
    };
    let mut lines = vec![
        ends(
            width,
            Span::styled(title, bold(theme.focus.active)),
            recent.metadata(width - title.len() - 2, theme),
        ),
        Line::default(),
    ];
    if let Some(latest) = calls.last() {
        let label = compact_tool(latest, width + 12);
        let title = match label.split_once(" · ") {
            Some(("Terminal" | "Bash", command)) => format!("$ {}", clean(command, width - 2)),
            _ => clean(&label, width),
        };
        lines.push(Line::styled(title, theme.heading()));
        if latest.expanded {
            let limit = (height - 10).min(6);
            match &latest.output_preview {
                Some(ToolOutputPreview::Ready(data)) => {
                    for line in data.text.lines().take(limit) {
                        lines.push(Line::styled(clean(line, width), theme.secondary()));
                    }
                }
                Some(ToolOutputPreview::Loading { .. }) => {
                    lines.push(Line::styled("Loading output…", theme.muted()))
                }
                Some(ToolOutputPreview::Failed(_)) => {
                    lines.push(Line::styled("Output unavailable", theme.status.error))
                }
                None => {}
            }
        }
        lines.push(rule(width, theme));
        let visible = height.saturating_sub(lines.len() + 4);
        for card in &calls[calls.len().saturating_sub(visible)..] {
            let mark = recent.mark(card);
            lines.push(Line::from(vec![
                Span::styled(format!("{:<6}", mark.value()), bold(mark.color(theme))),
                Span::styled(compact_tool(card, width - 6), theme.secondary()),
            ]));
        }
    } else {
        lines.push(Line::styled(
            recent.status(),
            bold(run_state_color(run.state, theme)),
        ));
        lines.push(Line::styled(
            clean(&run.objective, width),
            theme.secondary(),
        ));
    }
    lines.resize(height - 3, Line::default());
    lines.extend(recent.progress(width, theme, false));
    frame.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn pulse(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let Some(run) = state.selected_run() else {
        return;
    };
    if area.width < 48 || area.height < 8 {
        return;
    }
    let recent = Recent::new(run);
    let center = area.inner(Margin::new(area.width.saturating_sub(94) / 2, 0));
    let plan = if center.height >= 11 {
        checklist(run)
    } else {
        Vec::new()
    };
    let y = center.y
        + center
            .height
            .saturating_sub(if plan.is_empty() { 8 } else { 10 })
            / 2;
    let cat = Rect::new(center.x + 1, y, 16, 7);
    let body = Rect::new(center.x + 22, y, center.width - 24, 7);
    let width = usize::from(body.width);
    frame.render_widget(Paragraph::new(crate::splash::small_cat(theme)), cat);
    let running = matches!(run.state, RunState::Running | RunState::Preparing);
    let accent = if running {
        theme.focus.active
    } else {
        run_state_color(run.state, theme)
    };
    let icon = if running {
        spinner_frame(state.tick).to_string()
    } else {
        run_state_dot(run.state).to_owned()
    };
    let title = Span::styled(
        format!("{icon}  {}", recent.status().to_uppercase()),
        bold(accent),
    );
    let subtitle = if let Some(card) = recent.calls.last() {
        step(
            recent.mark(card),
            compact_tool(card, width - 3),
            state.tick,
            theme,
        )
    } else {
        Line::default()
    };
    let metadata = recent.metadata(width.saturating_sub(title.width() + 2), theme);
    let mut lines = vec![
        ends(width, title, metadata),
        Line::default(),
        Line::styled(clean(&run.objective, width), theme.heading()),
        subtitle,
    ];
    lines.extend(recent.progress(width, theme, true));
    frame.render_widget(Paragraph::new(lines), body);
    if !plan.is_empty() {
        let count = plan.len().min(usize::from(center.width / 18)).min(4);
        let slot = center.width / count as u16;
        for (i, &(mark, label)) in plan.iter().take(count).enumerate() {
            let rect = Rect::new(center.x + slot * i as u16, y + 8, slot, 1);
            let title = clean(label, usize::from(slot - 5));
            frame.render_widget(step(mark, title, state.tick, theme).centered(), rect);
        }
    }
    frame.render_widget(
        rule(center.width.into(), theme),
        Rect::new(center.x, center.bottom() - 1, center.width, 1),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use codypendent_protocol::{
        AgentMode, ArtifactId, ArtifactRef, ChangeSetId, DataClassification, RunId,
    };
    use ratatui::{backend::TestBackend, Terminal};

    fn call(label: &str, outcome: Option<ToolOutcome>) -> TranscriptEntry {
        TranscriptEntry::Tool(Box::new(ToolCard {
            tool: "acp:opaque".into(),
            label: Some(label.into()),
            status: if outcome.is_some() {
                ToolStatus::Completed
            } else {
                ToolStatus::Running
            },
            outcome,
            action: None,
            args_digest: None,
            artifact: None,
            approval_id: None,
            output_preview: None,
            expanded: false,
        }))
    }

    fn screen(
        state: &AppState,
        width: u16,
        height: u16,
        panel: fn(&mut Frame, Rect, &AppState, &Theme),
    ) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|f| {
                let area = f.area();
                panel(f, area, state, &Theme::dark());
            })
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .chunks(width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn panels_report_selected_commands_not_individual_test_results() {
        let mut state = AppState::new();
        let old = state.ensure_run(RunId::new(), "old".into(), AgentMode::Build);
        old.transcript.push(call(
            "Terminal · pytest stale",
            Some(ToolOutcome::Succeeded),
        ));
        let run = state.ensure_run(RunId::new(), "Fix parcel sizes".into(), AgentMode::Build);
        run.state = RunState::Running;
        run.activity = RunActivity::RunningTool("acp:opaque".into());
        run.transcript = vec![
            call("Read File · tests/pytest.ini", Some(ToolOutcome::Succeeded)),
            call(
                "Terminal · cargo test",
                Some(ToolOutcome::Failed {
                    message: "exit 1".into(),
                }),
            ),
            call("Terminal · /bin/zsh -lc 'python3 -B -m unittest'", None),
        ];
        for text in [
            screen(&state, 29, 12, sidebar),
            screen(&state, 44, 16, console),
            screen(&state, 68, 9, pulse),
        ] {
            assert!(text.contains("CHECKS") && text.contains("1 / 2"), "{text}");
            assert!(
                text.contains("1 failed") && text.contains("1 running"),
                "{text}"
            );
            assert!(
                !text.contains("stale") && !text.contains("passed"),
                "{text}"
            );
        }
        let text = screen(&state, 94, 12, pulse);
        assert!(text.contains("RUNNING CHECKS") && text.contains("Fix parcel sizes"));
    }

    #[test]
    fn sidebar_keeps_checklist_and_latest_patch_visible_on_small_screens() {
        let mut state = AppState::new();
        let run = state.ensure_run(RunId::new(), "Build".into(), AgentMode::Build);
        run.transcript = vec![
            TranscriptEntry::Model {
                text: "- [x] Reproduce\n- [ ] Repair".into(),
                rendered: None,
                model: None,
            },
            TranscriptEntry::Patch(PatchSummary {
                changeset_id: ChangeSetId::new(),
                files: vec!["src/parcel.rs".into(), "tests/parcel.rs".into()],
                additions: 42,
                deletions: 8,
                preview: String::new(),
                preview_truncated: false,
                review: None,
                expanded: false,
                artifact: ArtifactRef {
                    id: ArtifactId::new(),
                    media_type: "text/x-patch".into(),
                    byte_length: 0,
                    sha256: String::new(),
                    sensitivity: DataClassification::Internal,
                },
            }),
        ];
        let text = screen(&state, 29, 12, sidebar);
        for label in [
            "PLAN",
            "✓  Reproduce",
            "○  Repair",
            "parcel.rs",
            "+1 more",
            "+42",
            "−8",
            "No recent tool calls",
        ] {
            assert!(text.contains(label), "expected {label} in {text}");
        }
    }

    #[test]
    fn terminal_state_never_leaves_a_live_spinner_and_window_excludes_old_calls() {
        let mut state = AppState::new();
        let run = state.ensure_run(RunId::new(), "Review".into(), AgentMode::Build);
        run.state = RunState::Cancelled;
        run.transcript
            .push(call("Terminal · pytest old", Some(ToolOutcome::Succeeded)));
        run.transcript
            .extend((0..WINDOW).map(|_| call("Search · recent", None)));
        let text = screen(&state, 70, 10, pulse);
        assert!(
            text.contains("CANCELLED")
                && text.contains("RECENT TOOLS")
                && text.contains("96 unknown"),
            "{text}"
        );
        assert!(
            !text.contains("running") && !text.contains("CHECKS"),
            "{text}"
        );
    }
}
