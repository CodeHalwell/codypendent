//! The Terminal Cat welcome screen and workspace entry prompt.
use ratatui::{
    layout::{Alignment, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Paragraph},
    Frame,
};

use crate::{remote_ui::sanitize_terminal_text, render::truncate_display_width, Theme};

pub(crate) const MAX_SPLASH_WARNINGS: usize = 4;
const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// Reserve room for diagnostics and keyboard actions before adding the mark.
pub fn render_splash(
    frame: &mut Frame,
    tick: u64,
    stage: &str,
    warnings: &[String],
    ready: bool,
    needs_setup: bool,
    theme: &Theme,
) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }
    frame.render_widget(
        Block::default().style(Style::default().bg(theme.surface.background)),
        area,
    );
    let width = area.width.min(88);
    let height = usize::from(area.height);
    let available = height.saturating_sub(1 + usize::from(ready));
    let notices = diagnostics(warnings, available.saturating_sub(1), width, theme);
    let space = available - notices.len();
    let mut lines = splash_brand(space, width, theme);
    if !ready || height > 1 {
        lines.push(status(tick, stage, ready, needs_setup, width, theme));
    }
    lines.extend(notices);
    if ready {
        if space >= 2 {
            lines.push(Line::raw(""));
        }
        lines.push(enter(width, needs_setup, theme));
    }

    let rows = u16::try_from(lines.len()).unwrap_or(area.height);
    let content = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + area.height.saturating_sub(rows) / 2,
        width,
        rows,
    );
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), content);
}

const NAME: &str = "Codypendent";
const WIDTH: u16 = 73;
const MARK: [(&str, &str, &str); 7] = [
    (
        "  █▄        ▄█  ",
        "                   ",
        "                                   ",
    ),
    (
        " ▄███▄    ▄███▄ ",
        " ▄▄▄         ▄     ",
        "                   ▄            ▄  ",
    ),
    (
        " ██▀▀██████████ ",
        "█     ▄▄   ▄▄█ ▄  ▄",
        " ▄▄▄   ▄▄  ▄▄▄   ▄▄█  ▄▄  ▄▄▄  ▄█▄▄",
    ),
    (
        "▄███▄ ▀████████▄",
        "█    █  █ █  █ █  █",
        " █  █ █▄▄█ █  █ █  █ █▄▄█ █  █  █  ",
    ),
    (
        "███▀ ▄██▀▀▀▀▀███",
        "▀▄▄▄ ▀▄▄▀ ▀▄▄█ ▀▄▄█",
        " █▄▄▀ ▀▄▄▄ █  █ ▀▄▄█ ▀▄▄▄ █  █  ▀▄▄",
    ),
    (
        "▀██████████████▀",
        "               ▄▄▄▀",
        " █                                 ",
    ),
    (
        "  ▀▀████████▀▀  ",
        "                   ",
        "                                   ",
    ),
];

fn name(width: u16, theme: &Theme) -> Line<'static> {
    Line::styled(
        truncate_display_width(NAME, usize::from(width)),
        theme.heading(),
    )
    .centered()
}

fn pixels(row: &'static str, ink: ratatui::style::Color) -> impl Iterator<Item = Span<'static>> {
    row.split_inclusive('█')
        .flat_map(move |run| {
            let blank = run.trim_end_matches('█');
            let filled = &run[blank.len()..];
            [
                Span::styled(blank, Style::default().fg(ink)),
                Span::styled(filled, Style::default().fg(ink).bg(ink)),
            ]
        })
        .filter(|span| !span.content.is_empty())
}

fn brand_line(
    (cat, first, last): (&'static str, &'static str, &'static str),
    wide: bool,
    theme: &Theme,
) -> Line<'static> {
    let mut spans: Vec<_> = pixels(cat, theme.focus.active).collect();
    if wide {
        spans.push(Span::raw("   "));
        spans.extend(pixels(first, theme.text.heading));
        spans.extend(pixels(last, theme.text.secondary));
    }
    Line::from(spans).centered()
}

/// The same seven rows as the home screen without the wordmark.
pub(crate) fn small_cat(theme: &Theme) -> Vec<Line<'static>> {
    MARK.into_iter()
        .map(|row| brand_line(row, false, theme))
        .collect()
}

pub(crate) fn home_brand(width: u16, rows: u16, theme: &Theme) -> Vec<Line<'static>> {
    if width == 0 || rows == 0 {
        return vec![];
    }
    let wide = width >= WIDTH;
    if width < 16 || rows < if wide { 7 } else { 9 } {
        return vec![name(width, theme)];
    }
    let mut lines: Vec<_> = MARK
        .into_iter()
        .map(|row| brand_line(row, wide, theme))
        .collect();
    if !wide {
        lines.push(Line::raw(""));
        lines.push(name(width, theme));
    }
    lines
}

fn splash_brand(space: usize, width: u16, theme: &Theme) -> Vec<Line<'static>> {
    if space == 0 || width < 11 {
        return vec![];
    }
    let mut lines = home_brand(width, space.saturating_sub(1).max(1) as u16, theme);
    if space >= lines.len() + 2 {
        lines.push(Line::raw(""));
    }
    lines
}

fn status(
    tick: u64,
    stage: &str,
    ready: bool,
    needs_setup: bool,
    width: u16,
    theme: &Theme,
) -> Line<'static> {
    let (glyph, color) = match (ready, needs_setup) {
        (false, _) => (
            SPINNER[(tick % SPINNER.len() as u64) as usize],
            theme.status.running,
        ),
        (true, true) => ('▲', theme.status.warning),
        (true, false) => ('✓', theme.status.success),
    };
    Line::from(vec![
        Span::styled(format!("{glyph}  "), Style::default().fg(color)),
        Span::styled(one_line(stage, width.saturating_sub(3)), theme.secondary()),
    ])
}

fn enter(width: u16, needs_setup: bool, theme: &Theme) -> Line<'static> {
    let key = Style::default()
        .fg(theme.surface.background)
        .bg(theme.focus.active)
        .add_modifier(Modifier::BOLD);
    let label = match (needs_setup, width) {
        (true, 24..) => "  connect a model",
        (false, 23..) => "  open workspace",
        (true, 14..) => "  setup",
        (false, 13..) => "  open",
        _ => "",
    };
    Line::from(vec![
        Span::styled(if width < 7 { "ENTER" } else { " ENTER " }, key),
        Span::styled(label, theme.text()),
    ])
}

fn diagnostics(
    warnings: &[String],
    budget: usize,
    width: u16,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let rows = budget.min(MAX_SPLASH_WARNINGS + 1);
    let shown = if warnings.len() > rows.min(MAX_SPLASH_WARNINGS) {
        rows.saturating_sub(1)
    } else {
        warnings.len()
    };
    let mut lines: Vec<_> = warnings
        .iter()
        .take(shown)
        .map(|warning| {
            Line::styled(
                format!("! {}", one_line(warning, width.saturating_sub(2))),
                Style::default().fg(theme.status.warning),
            )
        })
        .collect();
    if rows > shown && warnings.len() > shown {
        let more = format!("+{} more · details in Issues", warnings.len() - shown);
        lines.push(Line::styled(one_line(&more, width), theme.muted()));
    }
    lines
}

fn one_line(text: &str, width: u16) -> String {
    let bounded: String = text.chars().take(4096).collect();
    truncate_display_width(
        &sanitize_terminal_text(&bounded).replace('\n', " "),
        usize::from(width),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_fits_docked_and_standalone_widths() {
        for (width, height, count) in [
            (73, 7, 7),
            (76, 15, 7),
            (60, 15, 9),
            (26, 11, 9),
            (17, 8, 1),
            (75, 4, 1),
        ] {
            let rows = home_brand(width, height, &Theme::dark());
            assert_eq!(rows.len(), count);
            assert!(rows.iter().all(|line| line.width() <= usize::from(width)));
            assert!(rows
                .iter()
                .filter(|line| line.width() > 0)
                .all(|line| line.alignment == Some(Alignment::Center)));
            if width >= WIDTH && height >= 7 {
                assert!(rows.iter().all(|line| line.width() == usize::from(WIDTH)));
                assert!(rows[3].to_string().starts_with("▄███▄ ▀████████▄"));
            } else {
                assert_eq!(rows.last().unwrap().to_string(), NAME);
            }
        }
    }

    #[test]
    fn compact_mark_fits_even_below_the_width_of_the_name() {
        assert!(home_brand(0, 10, &Theme::light()).is_empty());
        assert!(home_brand(80, 0, &Theme::light()).is_empty());
        for width in 1..=100 {
            for height in 1..=12 {
                let rows = home_brand(width, height, &Theme::light());
                assert!(rows.len() <= usize::from(height));
                assert!(rows.iter().all(|row| row.width() <= usize::from(width)));
            }
        }
    }
}
