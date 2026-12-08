use crate::state::ModelContextEdit;
use crate::{Action, AppState, Intent, Overlay};
use codypendent_protocol::ModelId;

pub(crate) fn begin(state: &mut AppState) {
    if !matches!(state.overlay, Overlay::ModelPicker { .. } | Overlay::None) {
        return;
    }
    let (query, selected, return_to_picker) = match &state.overlay {
        Overlay::ModelPicker { query, selected } => (query.clone(), *selected, true),
        _ => (String::new(), 0, false),
    };
    let id = if return_to_picker {
        state.focused_model().map(|card| card.id.clone())
    } else {
        state
            .pending_model
            .clone()
            .or_else(|| state.selected_run().and_then(|run| run.model.clone()))
            .or_else(|| state.focused_model().map(|card| card.id.clone()))
    };
    let Some(card) = id.and_then(|id| state.models.iter().find(|card| card.id == id)) else {
        state.notice = Some((
            "select a local model in /model first".into(),
            state.tick + 40,
        ));
        return;
    };
    let Some((_, current)) = state
        .local_context_models
        .iter()
        .find(|(id, _)| id == &card.id)
    else {
        state.notice = Some((
            "this model does not support local context editing".into(),
            state.tick + 40,
        ));
        return;
    };
    let current = *current;
    let buffer = current.map(|value| value.to_string()).unwrap_or_default();
    state.overlay = Overlay::ModelContextEdit(ModelContextEdit {
        model_id: card.id.clone(),
        current,
        cursor: buffer.len(),
        buffer,
        query,
        selected,
        return_to_picker,
        error: None,
    });
}

pub(crate) fn submit(state: &mut AppState, mut edit: ModelContextEdit) {
    if state.model_context_saving.is_some() {
        // A save is already in flight: the footer says Esc returns while it
        // finishes, so Enter stays a no-op instead of erroring about a save
        // the user cannot influence. The editor stays open either way.
        state.overlay = Overlay::ModelContextEdit(edit);
        return;
    }
    if let Ok(tokens) = edit.buffer.trim().parse::<u64>() {
        if tokens > 0 {
            state.model_context_saving = Some(edit.model_id.clone());
            state.outbox.push(Intent::SetModelContext {
                model_id: edit.model_id.clone(),
                tokens,
            });
            edit.error = None;
        } else {
            edit.error = Some("enter a positive whole number of tokens".into());
        }
    } else {
        edit.error = Some("enter a positive whole number of tokens".into());
    }
    state.overlay = Overlay::ModelContextEdit(edit);
}

pub(crate) fn clear(state: &mut AppState) {
    if let Overlay::ModelContextEdit(edit) = &mut state.overlay {
        if state.model_context_saving.as_ref() != Some(&edit.model_id) {
            edit.buffer.clear();
            edit.cursor = 0;
            edit.error = None;
        }
    }
}

pub(crate) fn close(state: &mut AppState, edit: ModelContextEdit) {
    state.overlay = if edit.return_to_picker {
        Overlay::ModelPicker {
            query: edit.query,
            selected: edit.selected,
        }
    } else {
        Overlay::None
    };
}

pub(crate) fn saved(state: &mut AppState, model_id: ModelId, result: Result<u64, String>) {
    if state.model_context_saving.as_ref() != Some(&model_id) {
        return;
    }
    state.model_context_saving = None;
    let matches =
        matches!(&state.overlay, Overlay::ModelContextEdit(edit) if edit.model_id == model_id);
    match result {
        Ok(tokens) => {
            if let Some(card) = state.models.iter_mut().find(|card| card.id == model_id) {
                card.context_tokens = Some(tokens);
            }
            if let Some((_, current)) = state
                .local_context_models
                .iter_mut()
                .find(|(id, _)| id == &model_id)
            {
                *current = Some(tokens);
            }
            if matches {
                if let Overlay::ModelContextEdit(edit) = std::mem::take(&mut state.overlay) {
                    close(state, edit);
                }
            }
            crate::reduce(state, Action::Notice(format!("{}: {tokens} context tokens for new runs; running runs keep their current size", model_id.0)));
        }
        Err(error) => {
            let error = crate::state::sanitize_failure_text(&error);
            if let Overlay::ModelContextEdit(edit) = &mut state.overlay {
                if edit.model_id == model_id {
                    edit.error = Some(error.clone());
                }
            }
            crate::reduce(
                state,
                Action::Issue(format!("could not save context size: {error}")),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{map_accessible_input, ModelCard, ModelLocationLabel, ModelReadiness};
    fn state() -> AppState {
        let mut state = AppState::new();
        state.models = vec![ModelCard {
            id: ModelId("local".into()),
            provider: "openai-compatible".into(),
            readiness: ModelReadiness::Ready,
            location: Some(ModelLocationLabel::Local),
            cost_per_1k_usd: None,
            context_tokens: Some(262144),
        }];
        state.local_context_models = vec![(ModelId("local".into()), Some(32768))];
        state.pending_model = Some(ModelId("local".into()));
        state.composer = "keep my draft".into();
        state.composer_cursor = state.composer.len();
        state
    }
    fn value(state: &mut AppState, text: &str) {
        crate::reduce(state, Action::DeleteToLineStart);
        crate::reduce(state, Action::InputPaste(text.into()));
    }
    #[test]
    fn focused_editor_preserves_filter_pin_draft_and_running_window() {
        let mut state = state();
        let run = state.ensure_run(
            codypendent_protocol::RunId::new(),
            "active".into(),
            codypendent_protocol::AgentMode::Build,
        );
        run.model = Some(ModelId("local".into()));
        run.context_breakdown = Some(crate::state::ContextBreakdown {
            used_tokens: 8192,
            window_tokens: 32768,
            system_tokens: 1,
            tool_tokens: 1,
            transcript_tokens: 8190,
        });
        run.context_percent = Some(25);
        run.state = codypendent_protocol::RunState::Running;
        state.overlay = Overlay::ModelPicker {
            query: "local".into(),
            selected: 0,
        };
        crate::reduce(&mut state, Action::EditModelContext);
        assert!(matches!(&state.overlay,Overlay::ModelContextEdit(edit) if edit.buffer=="32768"));
        value(&mut state, "16384");
        crate::reduce(&mut state, Action::InputSubmit);
        assert_eq!(
            state.drain_outbox(),
            vec![Intent::SetModelContext {
                model_id: ModelId("local".into()),
                tokens: 16384
            }]
        );
        assert_eq!(state.models[0].context_tokens, Some(262144));
        crate::reduce(
            &mut state,
            Action::ModelContextSaved {
                model_id: ModelId("local".into()),
                result: Ok(16384),
            },
        );
        assert!(matches!(&state.overlay,Overlay::ModelPicker{query,..} if query=="local"));
        assert_eq!(state.models[0].context_tokens, Some(16384));
        assert_eq!(state.composer, "keep my draft");
        assert_eq!(state.pending_model, Some(ModelId("local".into())));
        assert_eq!(
            state.runs[0].context_breakdown.unwrap().window_tokens,
            32768
        );
        state.overlay = Overlay::None;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(180, 35)).unwrap();
        terminal
            .draw(|frame| crate::render(frame, &state, &crate::Theme::dark()))
            .unwrap();
        assert!(terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
            .contains("32k"));
    }
    #[test]
    fn invalid_values_and_failed_saves_keep_the_editor_truthful() {
        for input in ["0", "-1", "", "1.5", "18446744073709551616"] {
            let mut state = state();
            begin(&mut state);
            value(&mut state, input);
            crate::reduce(&mut state, Action::InputSubmit);
            assert!(state.drain_outbox().is_empty());
            assert!(
                matches!(&state.overlay,Overlay::ModelContextEdit(edit) if edit.error.is_some())
            );
            assert_eq!(state.models[0].context_tokens, Some(262144));
        }
        let mut state = state();
        begin(&mut state);
        value(&mut state, "3000000");
        crate::reduce(&mut state, Action::InputSubmit);
        crate::reduce(
            &mut state,
            Action::ModelContextSaved {
                model_id: ModelId("local".into()),
                result: Err("exceeds local model limit".into()),
            },
        );
        assert!(
            matches!(&state.overlay,Overlay::ModelContextEdit(edit) if edit.buffer=="3000000" && edit.error.as_deref()==Some("exceeds local model limit"))
        );
        assert!(state.model_context_saving.is_none());
    }
    #[test]
    fn context_palette_command_uses_the_selected_model() {
        let mut state = state();
        crate::reduce(&mut state, Action::OpenPalette);
        crate::reduce(&mut state, Action::InputPaste("model-context".into()));
        crate::reduce(&mut state, Action::InputSubmit);
        assert!(
            matches!(&state.overlay,Overlay::ModelContextEdit(edit) if edit.model_id.0=="local" && edit.current==Some(32768))
        );
    }
    #[test]
    fn unsupported_rows_do_not_open_an_editor_or_write() {
        let mut state = state();
        state.local_context_models.clear();
        state.overlay = Overlay::ModelPicker {
            query: String::new(),
            selected: 0,
        };
        begin(&mut state);
        assert!(matches!(state.overlay, Overlay::ModelPicker { .. }));
        assert!(state.drain_outbox().is_empty());
    }
    #[test]
    fn save_completion_does_not_reopen_a_closed_editor() {
        let mut state = state();
        begin(&mut state);
        value(&mut state, "16384");
        crate::reduce(&mut state, Action::InputSubmit);
        state.drain_outbox();
        crate::reduce(&mut state, Action::InputCancel);
        state.overlay = Overlay::Help;
        crate::reduce(
            &mut state,
            Action::ModelContextSaved {
                model_id: ModelId("local".into()),
                result: Ok(16384),
            },
        );
        assert!(matches!(state.overlay, Overlay::Help));
        assert_eq!(state.composer, "keep my draft");
        assert_eq!(state.models[0].context_tokens, Some(16384));
    }
    #[test]
    fn accessible_editor_and_keyboard_shortcut_share_the_save_intent() {
        let mut state = state();
        state.overlay = Overlay::ModelPicker {
            query: String::new(),
            selected: 0,
        };
        let event = crossterm::event::Event::Key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('e'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
        assert_eq!(
            crate::map_event(&event, state.input_mode(), 120, &[]),
            Action::EditModelContext
        );
        for line in ["edit-context", "clear-context", "type 8192", "enter"] {
            for action in map_accessible_input(line, state.input_mode()) {
                crate::reduce(&mut state, action);
            }
        }
        assert_eq!(
            state.drain_outbox(),
            vec![Intent::SetModelContext {
                model_id: ModelId("local".into()),
                tokens: 8192
            }]
        );
        assert!(crate::accessible_snapshot(&state).contains("Saving context size"));
    }
}
