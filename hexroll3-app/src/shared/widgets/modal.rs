/*
// Copyright (C) 2020-2026 Pen, Dice & Paper
//
// This program is dual-licensed under the following terms:
//
// Option 1: GNU Affero General Public License (AGPL)
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as
// published by the Free Software Foundation, either version 3 of the
// License, or (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program. If not, see <http://www.gnu.org/licenses/>.
//
// Option 2: Commercial License
// For commercial use, you are required to obtain a separate commercial
// license. Please contact ithai at pendicepaper.com
// for more information about commercial licensing terms.
*/

use bevy::{
    prelude::*,
    ui::UiSystems,
    window::{CursorIcon, PrimaryWindow, SystemCursorIcon},
};
use bevy_ui_text_input::{TextInputBuffer, text_input_pipeline::TextInputPipeline};

use super::cursor::PointerExclusivityIsPreferred;
use cosmic_text::Cursor as CosmicCursor;
use cosmic_text::{Action, Edit, Motion, Selection};

pub struct ModalPlugin;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, States)]
pub enum DiscreteAppState {
    #[default]
    Normal,
    Modal,
}

#[derive(SubStates, Clone, PartialEq, Eq, Hash, Debug, Default)]
#[source(DiscreteAppState = DiscreteAppState::Modal)]
pub enum ModalState {
    #[default]
    Dialog,
    Spinner,
}

impl Plugin for ModalPlugin {
    fn build(&self, app: &mut App) {
        app.init_state::<DiscreteAppState>()
            .add_sub_state::<ModalState>()
            .add_systems(OnEnter(DiscreteAppState::Modal), on_entering_modal_state)
            .add_systems(OnExit(DiscreteAppState::Modal), on_exiting_modal_state)
            .add_systems(
                Update,
                on_modal_keys.run_if(in_state(DiscreteAppState::Modal)),
            )
            .add_systems(
                PostUpdate,
                apply_autocomplete_on_text_input
                    .after(UiSystems::PostLayout)
                    .run_if(in_state(DiscreteAppState::Modal)),
            );
    }
}

#[derive(Component)]
pub struct ModalWindow;

#[derive(Component)]
struct Dimmer;

fn on_entering_modal_state(mut commands: Commands, dimmer: Query<Entity, With<Dimmer>>) {
    if dimmer.is_empty() {
        commands
            .spawn((
                Name::new("Modal Dimmer"),
                Dimmer,
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                ZIndex(998),
                BackgroundColor(Color::srgba_u8(0, 0, 0, 200)),
                PointerExclusivityIsPreferred,
            ))
            .observe(
                |_: On<Pointer<Click>>,
                 mut next_state: ResMut<NextState<DiscreteAppState>>,
                 sub_state: Res<State<ModalState>>| {
                    match sub_state.get() {
                        ModalState::Dialog => {
                            next_state.set(DiscreteAppState::Normal);
                        }
                        ModalState::Spinner => {}
                    }
                },
            );
    }
}

fn on_exiting_modal_state(
    mut commands: Commands,
    modals: Query<Entity, With<ModalWindow>>,
    dimmer: Query<Entity, With<Dimmer>>,
    window: Single<Entity, With<PrimaryWindow>>,
) {
    for modal in modals.iter() {
        commands.entity(modal).try_despawn();
    }
    for dimmer in dimmer.iter() {
        commands.entity(dimmer).try_despawn();
    }
    // NOTE: This is for when we existed the modal via clicking
    // a button, and the cursor was modified when the button
    // was hovered on.
    commands
        .entity(*window)
        .insert(CursorIcon::System(SystemCursorIcon::Default));
}

fn on_modal_keys(
    key: Res<ButtonInput<KeyCode>>,
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    sub_state: Res<State<ModalState>>,
) {
    if key.just_pressed(KeyCode::Escape) && *sub_state == ModalState::Dialog {
        next_state.set(DiscreteAppState::Normal);
    }
}

#[derive(Component)]
pub struct AutoCompleteInput(pub Vec<String>);

pub fn apply_autocomplete_on_text_input(
    mut prev_text: Local<String>,
    mut filter_field: Query<(&mut TextInputBuffer, &AutoCompleteInput)>,
    mut pipeline: ResMut<TextInputPipeline>,
    mut timer: Local<Option<f32>>,
    time: Res<Time>,
) {
    let Ok((mut buffer, auto_complete_data)) = filter_field.single_mut() else {
        *timer = None;
        *prev_text = String::new();
        return;
    };

    let font_system = &mut pipeline.font_system;
    let current = buffer.get_text();
    let mut editor = buffer.editor.borrow_with(font_system);

    let pos = editor.cursor();

    let current = &current[..pos.index];

    let text_buffer_changed = current != *prev_text;
    if text_buffer_changed {
        let timer_should_reset = current.len() > prev_text.len();
        *prev_text = current.to_string();
        *timer = if timer_should_reset { Some(0.1) } else { None };
        return;
    }

    let Some(remaining) = *timer else {
        return;
    };
    let remaining = remaining - time.delta_secs();
    if remaining > 0.0 {
        *timer = Some(remaining);
        return;
    }
    *timer = None;

    // Perform auto-completion
    let current_lower = current.to_lowercase();
    let Some(full) = auto_complete_data
        .0
        .iter()
        .find(|t| t.to_lowercase().starts_with(&current_lower) && t.len() > current.len())
        .cloned()
    else {
        return;
    };

    let typed_len = current.len();
    let full_len = full.len();

    // Update the buffer and select till the end of the match
    editor.action(Action::Motion(Motion::BufferStart));
    let start = editor.cursor();
    editor.set_selection(Selection::Normal(start));
    editor.action(Action::Motion(Motion::BufferEnd));
    editor.insert_string(&full, None);

    editor.set_selection(Selection::Normal(CosmicCursor::new(0, full_len)));
    editor.set_cursor(CosmicCursor::new(0, typed_len));
}
