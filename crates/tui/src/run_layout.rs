//! Presentation of the conversation during a run, independent of the F2 workspace.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunLayout {
    Focus,
    #[default]
    Workbench,
    Patch,
    Timeline,
    Console,
    Pulse,
    Studio,
}

impl RunLayout {
    /// Stable order for the numbered picker and `/layout 1` through `/layout 7`.
    pub const ALL: [Self; 7] = [
        Self::Focus,
        Self::Workbench,
        Self::Patch,
        Self::Timeline,
        Self::Console,
        Self::Pulse,
        Self::Studio,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Focus => "Focus",
            Self::Workbench => "Workbench",
            Self::Patch => "Patch",
            Self::Timeline => "Timeline",
            Self::Console => "Console",
            Self::Pulse => "Pulse",
            Self::Studio => "Studio",
        }
    }

    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::Focus => "Conversation with grouped activity",
            Self::Workbench => "Conversation, plan, changes and tests",
            Self::Patch => "Code changes alongside progress",
            Self::Timeline => "Run milestones in chronological order",
            Self::Console => "Tool log and command output",
            Self::Pulse => "At-a-glance progress with Terminal Cat",
            Self::Studio => "Conversation, code diff and workbench together",
        }
    }

    /// Saved names and direct commands require an exact match. Filtering alone
    /// must never silently commit a different layout.
    #[must_use]
    pub fn parse(input: &str) -> Option<Self> {
        let word = input.trim();
        if word.bytes().all(|c| c.is_ascii_digit()) {
            let index = word.parse::<usize>().ok()?.checked_sub(1)?;
            return Self::ALL.get(index).copied();
        }
        Self::ALL
            .into_iter()
            .find(|view| view.name().eq_ignore_ascii_case(word))
    }

    pub(crate) fn matching(query: &str) -> Vec<Self> {
        let needle = query.trim().to_ascii_lowercase();
        if let Some(view) = Self::parse(&needle) {
            return vec![view];
        }
        Self::ALL
            .into_iter()
            .filter(|view| view.name().to_ascii_lowercase().contains(&needle))
            .collect()
    }

    pub(crate) const fn index(self) -> usize {
        self as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        accessible_snapshot, map_accessible_input, reduce, Action, AppState, InputMode, Intent,
        LayoutMode, Overlay,
    };

    fn command(state: &mut AppState, text: &str) {
        for c in text.chars() {
            reduce(state, Action::InputChar(c));
        }
        reduce(state, Action::InputSubmit);
    }

    #[test]
    fn run_layout_picker_opens_on_workbench_then_the_last_choice() {
        let mut state = AppState::new();
        assert_eq!(state.run_layout, RunLayout::Workbench);
        command(&mut state, "/layout");
        assert_eq!(state.input_mode(), InputMode::Palette);
        assert!(matches!(
            state.overlay,
            Overlay::RunLayoutPicker { selected: 1, .. }
        ));
        let snapshot = accessible_snapshot(&state);
        assert!(snapshot.contains("Highlighted layout 2 of 7"));
        assert!(snapshot.contains("Workbench (current)"));
        reduce(&mut state, Action::SelectNext);
        reduce(&mut state, Action::InputSubmit);
        assert_eq!(state.run_layout, RunLayout::Patch);
        assert_eq!(
            state.drain_outbox(),
            vec![Intent::SetRunLayout(RunLayout::Patch)]
        );
        command(&mut state, "/layout");
        assert!(matches!(
            state.overlay,
            Overlay::RunLayoutPicker { selected: 2, .. }
        ));
        reduce(&mut state, Action::SelectLast);
        reduce(&mut state, Action::InputCancel);
        assert_eq!(state.overlay, Overlay::None);
        assert_eq!(state.run_layout, RunLayout::Patch);
        assert!(state.drain_outbox().is_empty());
    }

    #[test]
    fn run_layout_direct_commands_are_local_for_all_seven_choices() {
        let mut state = AppState::new();
        reduce(&mut state, Action::ToggleLayout);
        for (i, layout) in RunLayout::ALL.into_iter().enumerate() {
            assert_eq!(layout.index(), i);
            for arg in [
                layout.name().to_uppercase(),
                (i + 1).to_string(),
                format!("{:02}", i + 1),
            ] {
                command(&mut state, &format!("/layout {arg}"));
                assert_eq!(state.run_layout, layout);
                assert_eq!(state.layout, LayoutMode::Workspace);
                assert_eq!(state.overlay, Overlay::None);
                assert!(state.composer.is_empty());
                assert_eq!(state.drain_outbox(), vec![Intent::SetRunLayout(layout)]);
            }
        }
    }

    #[test]
    fn run_layout_invalid_input_never_selects_or_sends_a_prompt() {
        let mut state = AppState::new();
        for arg in ["0", "8", "+1", "unknown", "focus extra"] {
            command(&mut state, &format!("/layout {arg}"));
            reduce(&mut state, Action::InputSubmit);
            assert!(matches!(state.overlay, Overlay::RunLayoutPicker { .. }));
            reduce(&mut state, Action::InputCancel);
            assert_eq!(state.run_layout, RunLayout::Workbench);
            assert!(state.drain_outbox().is_empty());
        }
        reduce(&mut state, Action::InputPaste("/layout 7".into()));
        assert_eq!(state.run_layout, RunLayout::Workbench);
        reduce(&mut state, Action::InputSubmit);
        assert_eq!(
            state.drain_outbox(),
            vec![Intent::SetRunLayout(RunLayout::Studio)]
        );
    }

    #[test]
    fn run_layout_cooked_commands_and_filtered_clicks_keep_drafts() {
        let mut state = AppState::new();
        reduce(&mut state, Action::InputPaste("unfinished draft".into()));
        for action in map_accessible_input("/layout console", state.input_mode()) {
            reduce(&mut state, action);
        }
        assert_eq!(state.run_layout, RunLayout::Console);
        reduce(&mut state, Action::OpenRunLayoutPicker);
        reduce(&mut state, Action::InputPaste("pul".into()));
        assert!(accessible_snapshot(&state).contains("Highlighted layout 1 of 1"));
        reduce(&mut state, Action::ActivateRow(0));
        assert_eq!(state.run_layout, RunLayout::Pulse);
        assert_eq!(state.composer, "unfinished draft");
        assert_eq!(
            state.drain_outbox(),
            vec![
                Intent::SetRunLayout(RunLayout::Console),
                Intent::SetRunLayout(RunLayout::Pulse)
            ]
        );
    }
}
