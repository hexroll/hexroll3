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
use bevy::{input_focus::InputFocus, platform::collections::HashSet, prelude::*};
use bevy_ui_text_input::{actions::TextInputAction, *};
use hexx::Hex;
use rand::distributions::Alphanumeric;
use rand::{Rng, seq::index::sample};

use crate::clients::http::save_vtt_state;
use crate::clients::{setup_group_mode, setup_solo_mode};
use crate::hud::ShowTransientUserMessage;
use crate::hexmap::{
    HexFeature, spawn_feature_knobs, spawn_terrain_knobs, spawn_volume_knobs,
    tune_editor_for_realm_type, tune_editor_params_for_realm_type,
    tune_editor_terrain_for_realm_type,
};
use crate::shared::widgets::knob::{KnobMain, ResetKnob};
use crate::vtt::network::NetworkContext;
use crate::{
    clients::{
        RemoteBackendEvent, StandaloneBackendEvent,
        controller::{
            PostMapLoadedOp, RequestMapFromBackend, RequestMapResult,
            RequestSandboxFromBackend, RequestVttSessionFromBackend,
        },
        available_editions,
        model::SandboxMode,
        roll_new_sandbox,
    },
    hexmap::{
        GenerateHexMap, HexMapTileMaterials, MapEditor, PenType, TerrainType,
        elements::{HexMapData, HexMapToolState, VttDataState},
        terrain_generator,
    },
    shared::{
        settings::{SandboxRef, UserSettings},
        vtt::{HexMapMode, LoadVttState, VttData},
        widgets::{
            Button, ButtonSpawner, InputSpawner, LayoutSpawner, TextButton, border_radius_pct,
            modal::{DiscreteAppState, ModalWindow},
            text_centered,
        },
    },
    vtt::network::ConnectVtt,
};

pub struct MainMenuPlugin;

impl Plugin for MainMenuPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(show_pairing_modal)
            .add_observer(show_join_vtt_modal)
            .add_observer(show_sandbox_options)
            .add_observer(fetch_map_result);
    }
}

#[derive(Event)]
pub struct OpenPairingModal;
#[derive(Event)]
pub struct OpenJoinVTTModal;

#[derive(Component)]
struct SandboxIdInput;

#[derive(Component)]
struct VttNodeNameInput;

use chrono::Utc;

use super::OpenSandboxOptionsModal;

fn time_ago(timestamp: u64) -> String {
    let now = Utc::now().timestamp() as u64;
    let elapsed = now - timestamp;

    let one_minute = 60;
    let one_hour = one_minute * 60;
    let one_day = one_hour * 24;
    let one_week = one_day * 7;
    let one_month = one_day * 30;

    match elapsed {
        _ if elapsed < one_minute => format!("just now"),
        _ if elapsed < one_hour => {
            let minutes = elapsed / one_minute;
            format!(
                "{} minute{} ago",
                minutes,
                if minutes > 1 { "s" } else { "" }
            )
        }
        _ if elapsed < one_day => {
            let hours = elapsed / one_hour;
            format!("{} hour{} ago", hours, if hours > 1 { "s" } else { "" })
        }
        _ if elapsed < one_week => {
            let days = elapsed / one_day;
            format!("{} day{} ago", days, if days > 1 { "s" } else { "" })
        }
        _ if elapsed < one_month => {
            let weeks = elapsed / one_week;
            format!("{} week{} ago", weeks, if weeks > 1 { "s" } else { "" })
        }
        _ => {
            let months = elapsed / one_month;
            format!("{} month{} ago", months, if months > 1 { "s" } else { "" })
        }
    }
}

fn show_sandbox_options(
    _: On<OpenSandboxOptionsModal>,
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    user_settings: Res<UserSettings>,
) {
    next_state.set(DiscreteAppState::Modal);
    commands
        .spawn(modal_window("PairSandboxDialog"))
        .with_children(|c| {
            c.spawn_row(AlignItems::Start, |c| {
                c.spawn_col(|c| {
                    // c.spawn_spacer();
                    c.spawn(text_centered("Your sandboxes"));
                    c.spawn_spacer();
                    c.spawn_list(|c| {
                        let mut sandboxes: Vec<_> = user_settings.sandboxes.iter().collect();
                        sandboxes.sort_by_key(|v| std::cmp::Reverse(v.last_used.unwrap_or(0)));
                        sandboxes.into_iter().for_each(|v| {
                            let v_sid = v.sandbox.clone().unwrap();
                            if v.local.unwrap_or(false) && !UserSettings::sandbox_exists(&v_sid) {
                                return;
                            }
                            let v_key = v.key.clone();
                            c.spawn_list_item(
                                &format!(
                                    "{} ({})",
                                    v.sandbox.clone().unwrap(),
                                    time_ago(v.last_used.clone().unwrap())
                                ),
                                Val::Px(360.0),
                                Val::Percent(20.0),
                            ).observe(
                                move |_: On<Pointer<Click>>, mut commands:Commands,
                                    mut user_settings: ResMut<UserSettings>, mut next_state: ResMut<NextState<DiscreteAppState>> | {
                                    if let Some(current_sandbox_id) = &user_settings.sandbox {
                                        if *current_sandbox_id == v_sid.to_owned() {
                                            next_state.set(DiscreteAppState::Normal);
                                            return;
                                        }
                                    }
                                    if v_key.is_none() {
                                        user_settings.local = Some(true);
                                    } else {
                                        user_settings.local = None;
                                    }
                                    commands.trigger(RequestSandboxFromBackend {
                                        sandbox_uid: v_sid.to_owned().to_string(),
                                        pairing_key: v_key.clone(),
                                    });
                                },
                            );
                        });
                    });
                    c.spawn_spacer();
                    c.spawn_text_button(
                        TextButton::from_text(
                            "Settings",
                            Button::from_image(asset_server.load("icons/icon-settings.ktx2"))
                                .button_size(Val::Px(60.0))
                                .image_size(Val::Px(32.0))
                                .border_radius(Val::Percent(20.0)),
                        )
                        .width(Val::Px(200.0)),
                    )
                    .observe(
                        |_: On<Pointer<Click>>,
                         mut commands: Commands,
                         modals: Query<Entity, With<ModalWindow>>| {
                            for modal in modals.iter() {
                                commands.entity(modal).try_despawn();
                            }
                            commands.run_system_cached(show_settings);
                        },
                    );
                });
                c.spawn_spacer();
                c.spawn_col(|c| {
                    c.spawn_spacer();
                    c.spawn_text_button(
                        TextButton::from_text(
                            "Roll a new sandbox",
                            Button::from_image(asset_server.load("icons/icon-dice-256.ktx2"))
                                .button_size(Val::Px(60.0))
                                .image_size(Val::Px(32.0))
                                .border_radius(Val::Percent(20.0)),
                        )
                        .width(Val::Px(360.0)),
                    )
                        .observe(|_: On<Pointer<Click>>,
                                  modals: Query<Entity, With<ModalWindow>>,
                                  mut commands: Commands | {
                                        for modal in modals.iter() {
                                            commands.entity(modal).try_despawn();
                                        }
                                        commands.run_system_cached(show_edition_options);
                                });
                    c.spawn_spacer();
                    c.spawn_text_button(
                        TextButton::from_text(
                            "Join a VTT session",
                            Button::from_image(asset_server.load("icons/icon-dice-256.ktx2"))
                                .button_size(Val::Px(60.0))
                                .image_size(Val::Px(32.0))
                                .border_radius(Val::Percent(20.0)),
                        )
                            .width(Val::Px(360.0))).observe(
                        |_: On<Pointer<Click>>,
                         mut commands: Commands,
                         modals: Query<Entity, With<ModalWindow>>| {
                            for modal in modals.iter() {
                                commands.entity(modal).despawn();
                            }
                            commands.trigger(OpenJoinVTTModal);
                        },
                    );
                    c.spawn_spacer();
                    c.spawn_text_button(
                        TextButton::from_text(
                            "Pair sandbox",
                            Button::from_image(asset_server.load("icons/icon-paste-256.ktx2"))
                                .button_size(Val::Px(60.0))
                                .image_size(Val::Px(32.0))
                                .border_radius(Val::Percent(20.0)),
                        )
                            .width(Val::Px(360.0))).observe(
                        |_: On<Pointer<Click>>,
                         mut commands: Commands,
                         modals: Query<Entity, With<ModalWindow>>| {
                            for modal in modals.iter() {
                                commands.entity(modal).despawn();
                            }
                            commands.trigger(OpenPairingModal);
                        },
                    );
                    c.spawn_spacer();
                    c.spawn_text_button(
                        TextButton::from_text(
                            "Quit to desktop",
                            Button::from_image(asset_server.load("icons/icon-exit-256.ktx2"))
                                .button_size(Val::Px(60.0))
                                .image_size(Val::Px(32.0))
                                .border_radius(Val::Percent(20.0)),
                        )
                            .width(Val::Px(360.0))).observe(
                        |_: On<Pointer<Click>>, mut exit: MessageWriter<AppExit>| {
                            exit.write(AppExit::Success);
                        },
                    );
                });
            });
        });
}

#[derive(Component)]
struct UiScaleSelector;

const UI_SCALE_OPTIONS: [(&str, f32); 6] = [
    ("0.5", 0.5),
    ("0.75", 0.75),
    ("1.0", 1.0),
    ("1.25", 1.25),
    ("1.5", 1.5),
    ("2.0", 2.0),
];

fn show_settings(
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    user_settings: Res<UserSettings>,
) {
    next_state.set(DiscreteAppState::Modal);
    let current_scale = user_settings.ui_scale_factor.unwrap_or(1.0);
    commands
        .spawn(modal_window("SettingsDialog"))
        .with_children(|c| {
            c.spawn(text_centered("User Interface Scale"));
            c.spawn_spacer();
            c.spawn_row_with_wrap(AlignItems::Center, |c| {
                for (label, scale) in UI_SCALE_OPTIONS {
                    c.spawn_text_button(TextButton::from_text(
                        label,
                        Button::from_image(asset_server.load("icons/icon-scale.ktx2"))
                            .button_size(Val::Px(40.0))
                            .image_size(Val::Px(24.0))
                            .border_radius(Val::Percent(20.0)),
                    ))
                    .insert_if(BorderColor::all(Color::WHITE), || scale == current_scale)
                    .insert(UiScaleSelector)
                    .observe(
                        move |trigger: On<Pointer<Click>>,
                              mut commands: Commands,
                              mut user_settings: ResMut<UserSettings>,
                              mut ui_scale: ResMut<UiScale>,
                              group: Query<Entity, With<UiScaleSelector>>| {
                            group.iter().for_each(|e| {
                                commands.entity(e).try_remove::<BorderColor>();
                            });
                            commands
                                .entity(trigger.entity)
                                .insert(BorderColor::all(Color::WHITE));
                            ui_scale.0 = scale;
                            user_settings.ui_scale_factor = Some(scale);
                            user_settings.save();
                        },
                    );
                }
            });
            c.spawn_spacer();
            c.spawn_text_button(
                TextButton::from_text(
                    "Close",
                    Button::from_image(asset_server.load("icons/icon-chevron-128-left.ktx2"))
                        .button_size(Val::Px(60.0))
                        .image_size(Val::Px(32.0))
                        .border_radius(Val::Percent(20.0)),
                )
                .width(Val::Px(200.0)),
            )
            .observe(
                |_: On<Pointer<Click>>,
                 mut commands: Commands,
                 modals: Query<Entity, With<ModalWindow>>| {
                    for modal in modals.iter() {
                        commands.entity(modal).try_despawn();
                    }
                    commands.trigger(OpenSandboxOptionsModal);
                },
            );
        });
}

fn show_edition_options(
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
) {
    next_state.set(DiscreteAppState::Modal);
    commands
        .spawn(modal_window("NewSandbox"))
        .with_children(|c| {
            c.spawn(text_centered("Choose your Edition"));
            c.spawn_spacer();
            c.spawn_row_with_wrap(AlignItems::Center, |c| {
                let mut button = |edition_name: &str| {
                    let edition_name = edition_name.to_string();
                    c.spawn_text_button(
                        TextButton::from_text(
                            &edition_name,
                            Button::from_image(asset_server.load(format!(
                                "icons/icon-{}.ktx2",
                                "earth"
                            )))
                            .button_size(Val::Px(60.0))
                            .image_size(Val::Px(48.0))
                            .border_radius(Val::Percent(20.0)),
                        )
                        .width(Val::Px(200.0)),
                    )
                    .observe(
                        move |_: On<Pointer<Click>>,
                              mut commands: Commands,
                              mut next_state: ResMut<NextState<DiscreteAppState>>,
                              modals: Query<Entity, With<ModalWindow>> | {
                            next_state.set(DiscreteAppState::Normal);
                            for modal in modals.iter() {
                                commands.entity(modal).try_despawn();
                            }
                            commands.run_system_cached_with(show_game_mode_options, NewSandboxParams {
                                edition: edition_name.to_string(),
                            });
                        },
                    );
                };
                for edition in available_editions() {
                    button(&edition);
                }
            });
        });
}

#[derive(Clone)]
struct NewSandboxParams {
    edition: String,
}

fn show_new_sandbox_options(
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
) {
    next_state.set(DiscreteAppState::Modal);
    commands
        .spawn(modal_window("NewSandbox"))
        .with_children(|c| {
            c.spawn(text_centered("Choose your first realm"));
            c.spawn_spacer();
            c.spawn_row_with_wrap(AlignItems::Center, |c| {
                let mut button = |realm_type: &str| {
                    let realm_type = realm_type.to_string();
                    c.spawn_text_button(
                        TextButton::from_text(
                            &realm_type,
                            Button::from_image(asset_server.load(format!("icons/icon-realm-{}.ktx2", realm_type.to_lowercase())))
                                .button_size(Val::Px(60.0))
                                .image_size(Val::Px(48.0))
                                .border_radius(Val::Percent(20.0)),
                        )
                        .width(Val::Px(200.0)),
                    )
                    .observe(
                        move |_: On<Pointer<Click>>,
                        mut next_state: ResMut<NextState<DiscreteAppState>>,
                        mut editor: ResMut<MapEditor>,
                        mut next_tool_state: ResMut<NextState<HexMapToolState>>
                        | {
                            next_tool_state.set(HexMapToolState::Edit);
                            editor.pen = PenType::TerrainMaker;
                            editor.terrain = TerrainType::MountainsHex;
                            editor.realm_type = format!("RealmType{}", realm_type);
                            tune_editor_terrain_for_realm_type(&mut editor, realm_type.as_str());
                            tune_editor_params_for_realm_type(&mut editor, realm_type.as_str());
                            editor.budget.target = 0;
                            next_state.set(DiscreteAppState::Normal);
                        },
                    );
                };
                button("Lands");
                button("Empire");
                button("Kingdom");
                button("Duchy");
            });
        });
}

fn show_advanced_generator(
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut commands: Commands,
    mut editor: ResMut<MapEditor>,
    asset_server: Res<AssetServer>,
) {
    tune_editor_for_realm_type(&mut editor, "Kingdom");
    next_state.set(DiscreteAppState::Modal);
    commands
        .spawn(modal_window_ex(
            "NewSandbox",
            node_modal_ex(Val::Percent(100.0), Val::Px(900.0)),
        ))
        .with_children(|c| {
            c.show_synthesizer_controls(&asset_server, &editor);
            c.spawn_text_button(TextButton::from_text(
                "Generate",
                Button::from_image(asset_server.load("icons/icon-dice.ktx2"))
                    .button_size(Val::Px(60.0))
                    .image_size(Val::Px(32.0))
                    .border_radius(Val::Percent(20.0)),
            ))
            .observe(
                move |_: On<Pointer<Click>>,
                      mut commands: Commands,
                      modals: Query<Entity, With<ModalWindow>>| {
                    for modal in modals.iter() {
                        commands.entity(modal).try_despawn();
                    }
                    commands.run_system_cached(initiate_generator);
                },
            );
        });
}

fn initiate_generator(
    mut commands: Commands,
    mut map: ResMut<HexMapData>,
    tiles: Res<HexMapTileMaterials>,
    mut editor: ResMut<MapEditor>,
) {
    editor.pen = PenType::Brush;
    editor.terrain = TerrainType::MountainsHex;
    let existing_pool_ids: HashSet<i32> = map
        .hexes
        .values()
        .filter(|tile| !tile.generated && tile.pool_id != 0)
        .map(|tile| tile.pool_id)
        .collect();
    terrain_generator(&mut map, &tiles, &mut editor, &existing_pool_ids);

    let mut placer = |feature: HexFeature, count: usize| {
        let coords_vec: Vec<Hex> = map
            .hexes
            .iter()
            .filter(|(_, tile)| !tile.generated && tile.feature == HexFeature::None)
            .map(|(hex, _)| *hex)
            .collect();

        let indices: Vec<usize> =
            sample(&mut rand::thread_rng(), coords_vec.len(), count).into_vec();

        indices.iter().for_each(|i| {
            if let Some(hex) = map.hexes.get_mut(&coords_vec[*i]) {
                hex.feature = feature.clone();
            }
        });
    };

    for (feature, knob) in editor.knobs.iter() {
        placer(feature.clone(), knob.target as usize);
    }

    commands.trigger(GenerateHexMap);
}

fn show_game_mode_options(
    input: In<NewSandboxParams>,
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    socket: Option<ResMut<NetworkContext>>,
) {
    if let Some(mut socket) = socket {
        socket.socket.close();
    }
    next_state.set(DiscreteAppState::Modal);
    let id = commands.spawn(modal_window("NewSandbox")).id();

    let v = input.clone();

    commands.entity(id).with_children(|c| {
        c.spawn(text_centered("Choose your game mode"));
        c.spawn_spacer();
        c.spawn_row_with_wrap(AlignItems::Center, |c| {
            c.spawn_text_button(
                TextButton::from_text(
                    "Referee",
                    Button::from_image(asset_server.load("icons/icon-earth.ktx2"))
                        .button_size(Val::Px(60.0))
                        .image_size(Val::Px(48.0))
                        .border_radius(Val::Percent(20.0)),
                )
                .width(Val::Px(200.0)),
            )
            .observe(
                move |_: On<Pointer<Click>>,
                      mut commands: Commands,
                      mut next_state: ResMut<NextState<DiscreteAppState>>,
                      mut user_settings: ResMut<UserSettings>,
                      modals: Query<Entity, With<ModalWindow>>| {
                    next_state.set(DiscreteAppState::Normal);
                    for modal in modals.iter() {
                        commands.entity(modal).try_despawn();
                    }
                    let Some(sandbox_id) = make_sandbox(&mut user_settings, v.clone()) else {
                        report_failed_roll(&mut commands);
                        return;
                    };
                    commands.run_system_cached(setup_group_mode);
                    open_new_sandbox(&mut commands, sandbox_id);
                    commands.run_system_cached(save_vtt_state);
                    commands.run_system_cached(show_new_sandbox_options);
                },
            );

            c.spawn_text_button(
                TextButton::from_text(
                    "Solo",
                    Button::from_image(asset_server.load("icons/icon-earth.ktx2"))
                        .button_size(Val::Px(60.0))
                        .image_size(Val::Px(48.0))
                        .border_radius(Val::Percent(20.0)),
                )
                .width(Val::Px(200.0)),
            )
            .observe(
                move |_: On<Pointer<Click>>,
                      mut commands: Commands,
                      mut next_state: ResMut<NextState<DiscreteAppState>>,
                      mut user_settings: ResMut<UserSettings>,
                      modals: Query<Entity, With<ModalWindow>>| {
                    next_state.set(DiscreteAppState::Normal);
                    for modal in modals.iter() {
                        commands.entity(modal).try_despawn();
                    }
                    let Some(sandbox_id) = make_sandbox(&mut user_settings, input.clone()) else {
                        report_failed_roll(&mut commands);
                        return;
                    };
                    commands.run_system_cached(setup_solo_mode);
                    open_new_sandbox(&mut commands, sandbox_id);
                    commands.run_system_cached(save_vtt_state);
                    commands.run_system_cached(show_advanced_generator);
                },
            );
        });
    });
}

fn show_pairing_modal(
    _: On<OpenPairingModal>,
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
) {
    next_state.set(DiscreteAppState::Modal);
    commands
        .spawn(modal_window("PairSandboxDialog"))
        .with_children(|c| {
            c.spawn(text_centered(
                "Copy your sandbox pairing key from the web \
                 application",
            ));
            c.spawn_spacer();
            c.spawn(text_centered("and paste it here:"));
            c.spawn_spacer();
            c.spawn_row(AlignItems::Center, |c| {
                c.spawn_button(
                    Button::from_image(asset_server.load("icons/icon-paste-256.ktx2"))
                        .button_size(Val::Px(60.0))
                        .image_size(Val::Px(32.0))
                        .border_radius(Val::Percent(20.0)),
                )
                .observe(
                    |_: On<Pointer<Click>>,
                     mut iq: Query<(Entity, &mut TextInputQueue), With<SandboxIdInput>>,
                     mut focus: ResMut<InputFocus>| {
                        let Some((e, mut iq)) = iq.iter_mut().next() else {
                            return;
                        };
                        focus.0 = Some(e);
                        iq.add(TextInputAction::Paste);
                    },
                );
                c.spawn_input(Val::Px(540.0), 18.0, SandboxIdInput)
                    .observe(|_: On<Pointer<Click>>| {});
            });
            c.spawn_spacer();
            c.spawn(text_centered("Then press play button to pair"));
            c.spawn_spacer();
            c.spawn_button(
                Button::from_image(asset_server.load("icons/icon-play-256.ktx2"))
                    .button_size(Val::Px(100.0))
                    .image_size(Val::Px(128.0))
                    .border_radius(Val::Percent(50.0)),
            )
            .observe(
                |_: On<Pointer<Click>>,
                 mut commands: Commands,
                 user_settings: Res<UserSettings>,
                 query: Query<&TextInputBuffer, With<SandboxIdInput>>,
                 mut next_state: ResMut<NextState<DiscreteAppState>>| {
                    if let Some(text) = query.iter().next() {
                        let pairing_text = text.get_text();
                        if pairing_text.len() == 40 {
                            let (sandbox_uid, pairing_key) = pairing_text.split_at(8);
                            if let Some(current_sandbox_id) = &user_settings.sandbox {
                                if current_sandbox_id == &sandbox_uid {
                                    next_state.set(DiscreteAppState::Normal);
                                    return;
                                }
                            }
                            commands.trigger(RemoteBackendEvent(RequestSandboxFromBackend {
                                sandbox_uid: sandbox_uid.to_string(),
                                pairing_key: Some(pairing_key.to_string()),
                            }));
                        } else {
                            // Handle the error case where the length is not as expected.
                        }
                    }
                },
            );
        });
}

fn show_join_vtt_modal(
    _: On<OpenJoinVTTModal>,
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
) {
    next_state.set(DiscreteAppState::Modal);
    commands
        .spawn(modal_window("JoinVTTDialog"))
        .with_children(|c| {
            c.spawn(text_centered("Copy & paste your VTT Sandbox code here:"));
            c.spawn_spacer();
            c.spawn_row(AlignItems::Center, |c| {
                c.spawn_button(
                    Button::from_image(asset_server.load("icons/icon-paste-256.ktx2"))
                        .button_size(Val::Px(60.0))
                        .image_size(Val::Px(32.0))
                        .border_radius(Val::Percent(20.0)),
                )
                .observe(
                    |_: On<Pointer<Click>>,
                     mut iq: Query<(Entity, &mut TextInputQueue), With<SandboxIdInput>>,
                     mut focus: ResMut<InputFocus>| {
                        let Some((e, mut iq)) = iq.iter_mut().next() else {
                            return;
                        };
                        focus.0 = Some(e);
                        iq.add(TextInputAction::Paste);
                    },
                );
                c.spawn_input(Val::Px(240.0), 40.0, SandboxIdInput)
                    .observe(|_: On<Pointer<Click>>| {});
            });
            c.spawn_spacer();
            c.spawn(text_centered("name your node:"));
            c.spawn_spacer();
            c.spawn_input(Val::Px(340.0), 40.0, VttNodeNameInput)
                .observe(|_: On<Pointer<Click>>| {});
            c.spawn_spacer();
            c.spawn(text_centered("and press the play button:"));
            c.spawn_spacer();
            c.spawn_button(
                Button::from_image(asset_server.load("icons/icon-play-256.ktx2"))
                    .button_size(Val::Px(100.0))
                    .image_size(Val::Px(128.0))
                    .border_radius(Val::Percent(50.0)),
            )
            .observe(
                |_: On<Pointer<Click>>,
                 mut commands: Commands,
                 user_settings: Res<UserSettings>,
                 sandbox_input: Query<
                    &TextInputBuffer,
                    (With<SandboxIdInput>, Without<VttNodeNameInput>),
                >,
                 node_input: Query<
                    &TextInputBuffer,
                    (With<VttNodeNameInput>, Without<SandboxIdInput>),
                >,
                 mut next_state: ResMut<NextState<DiscreteAppState>>| {
                    let Some(text) = sandbox_input.iter().next() else {
                        return;
                    };
                    let Some(node) = node_input.iter().next() else {
                        return;
                    };
                    let sandbox_uid = text.get_text();
                    let node_name = node.get_text();
                    if sandbox_uid.len() == 8 || sandbox_uid.len() == 10 {
                        if let Some(current_sandbox_id) = &user_settings.sandbox {
                            if current_sandbox_id == &sandbox_uid {
                                next_state.set(DiscreteAppState::Normal);
                                return;
                            }
                        }
                        if sandbox_uid.len() == 10 {
                            commands.trigger(RequestMapResult::Joined(sandbox_uid, node_name));
                        } else {
                            commands.trigger(RequestVttSessionFromBackend {
                                sandbox_uid,
                                node_name,
                            });
                        }
                    } else {
                        // TODO: handle failure here
                    }
                },
            );
        });
}

fn fetch_map_result(
    trigger: On<RequestMapResult>,
    mut user_settings: ResMut<UserSettings>,
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut next_vtt_data_state: ResMut<NextState<VttDataState>>,
    mut commands: Commands,
) {
    match trigger.event() {
        RequestMapResult::Loaded(sandbox_uid, pairing_key) => {
            user_settings.sandbox = Some(sandbox_uid.clone());
            user_settings.key = pairing_key.clone();
            user_settings.local = Some(pairing_key.is_none());
            if let Some(existing) = user_settings
                .sandboxes
                .iter_mut()
                .find(|s| s.sandbox.as_ref() == Some(&sandbox_uid))
            {
                existing.key = pairing_key.clone();
                existing.last_used = Some(chrono::Utc::now().timestamp() as u64);
            } else {
                user_settings.sandboxes.push(SandboxRef {
                    sandbox: Some(sandbox_uid.clone()),
                    local: Some(pairing_key.is_none()),
                    key: pairing_key.clone(),
                    last_used: Some(chrono::Utc::now().timestamp() as u64),
                });
            }
            commands.trigger(RequestMapFromBackend {
                post_map_loaded_op: PostMapLoadedOp::Initialize(SandboxMode::Referee),
            });
            commands.trigger(LoadVttState);
            next_state.set(DiscreteAppState::Normal);
            user_settings.save();
        }
        RequestMapResult::Joined(sandbox_uid, node_name) => {
            user_settings.sandbox = Some(sandbox_uid.clone());
            user_settings.key = Some("".to_string());
            user_settings.local = if sandbox_uid.len() == 10 {
                Some(true)
            } else {
                None
            };
            commands.trigger(RequestMapFromBackend {
                post_map_loaded_op: PostMapLoadedOp::Initialize(SandboxMode::Player),
            });
            let mut vtt_data = VttData::default();
            vtt_data.mode = HexMapMode::Player;
            vtt_data.node_name = node_name.to_string();
            // TODO: At this point we could still have some leftover vtt
            // data, specifically anything tokens related. We rely on the
            // vtt init message to trigger invalidate_state (from sync.rs)
            // to clean this up.
            // We could also invalidate state at this point, although
            // it might be redundant.
            // NOTE(vtt1): We explicitly avoid commands.trigger(TriggerLoadVttState {});
            // in player vtt sessions. This is reserved to the referee node.
            commands.insert_resource(vtt_data);
            next_vtt_data_state.set(VttDataState::Available);
            commands.trigger(ConnectVtt);
            next_state.set(DiscreteAppState::Normal);
        }
        RequestMapResult::Failed => {
            // TODO: handle failure here
        }
    }
}

fn node_modal() -> Node {
    node_modal_ex(Val::Auto, Val::Auto)
}

fn node_modal_ex(width: Val, max_width: Val) -> Node {
    Node {
        position_type: PositionType::Absolute,
        justify_self: JustifySelf::Center,
        align_self: AlignSelf::Center,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Start,
        flex_direction: FlexDirection::Column,
        padding: UiRect::new(Val::Px(30.0), Val::Px(30.0), Val::Px(30.0), Val::Px(30.0)),
        width,
        max_width,
        ..default()
    }
}

fn modal_window(name: &str) -> impl Bundle {
    modal_window_ex(name, node_modal())
}

fn modal_window_ex(name: &str, node: Node) -> impl Bundle {
    (
        Name::new(name.to_string()),
        ModalWindow,
        node,
        border_radius_pct(3.0),
        Pickable {
            should_block_lower: true,
            is_hoverable: true,
        },
        BackgroundColor(Srgba::new(0.0, 0.0, 0.0, 0.95).into()),
        ZIndex(999),
    )
}

pub trait PanelBuilder {
    fn show_synthesizer_controls(
        &mut self,
        asset_server: &AssetServer,
        editor: &MapEditor,
    ) -> &mut Self;
}

#[derive(Component)]
struct RealmTypeSelector;

impl PanelBuilder for bevy::ecs::relationship::RelatedSpawnerCommands<'_, ChildOf> {
    fn show_synthesizer_controls(
        &mut self,
        asset_server: &AssetServer,
        editor: &MapEditor,
    ) -> &mut Self {
        self.spawn_row_with_wrap(AlignItems::Center, |c| {
            let mut button = |realm_type: &str, is_default: bool| {
                let realm_type = realm_type.to_string();
                c.spawn_text_button(
                    TextButton::from_text(
                        &realm_type,
                        Button::from_image(asset_server.load(format!(
                            "icons/icon-realm-{}.ktx2",
                            realm_type.to_lowercase()
                        )))
                        .button_size(Val::Px(60.0))
                        .image_size(Val::Px(48.0))
                        .border_radius(Val::Percent(20.0)),
                    )
                    .width(Val::Px(200.0)),
                )
                .insert_if(BorderColor::all(Color::WHITE.with_alpha(1.00)), || {
                    is_default
                })
                .insert(RealmTypeSelector)
                .observe(
                    move |trigger: On<Pointer<Click>>,
                          group: Query<Entity, With<RealmTypeSelector>>,
                          mut commands: Commands,
                          mut editor: ResMut<MapEditor>,
                          knobs: Query<
                        Entity,
                        (With<KnobMain>, Without<RealmTypeSelector>),
                    >| {
                        group.iter().for_each(|e| {
                            commands.entity(e).try_remove::<BorderColor>();
                        });
                        commands
                            .entity(trigger.entity)
                            .insert((BorderColor::all(Color::WHITE.with_alpha(1.00)),));
                        tune_editor_for_realm_type(&mut editor, realm_type.as_str());
                        for k in knobs.iter() {
                            commands.entity(k).trigger(|entity| ResetKnob { entity });
                        }
                    },
                );
            };
            button("Lands", false);
            button("Empire", false);
            button("Kingdom", true);
            button("Duchy", false);
        });

        self.spawn_spacer();
        self.spawn_labeled_border("Realm Scale", |c| {
            c.spawn_row_with_wrap(AlignItems::Center, |c| {
                spawn_volume_knobs(c, &asset_server, &editor);
            });
        });
        self.spawn_spacer();
        self.spawn_labeled_border("Realm Biomes", |c| {
            c.spawn_row_with_wrap(AlignItems::Center, |c| {
                spawn_terrain_knobs(c, &asset_server, &editor);
            });
        });
        self.spawn_spacer();
        self.spawn_labeled_border("Realm Features", |c| {
            c.spawn_row_with_wrap(AlignItems::Center, |c| {
                spawn_feature_knobs(c, &asset_server, &editor);
            });
        });
        self.spawn_spacer();
        self
    }
}

fn make_sandbox(user_settings: &mut UserSettings, input: NewSandboxParams) -> Option<String> {
    let mut rng = rand::thread_rng();
    let sandbox_id: String = (0..10).map(|_| rng.sample(Alphanumeric) as char).collect();
    if let Err(err) = roll_new_sandbox(&sandbox_id, &input.edition) {
        error!("Error rolling new sandbox: {err}");
        return None;
    }
    user_settings.sandbox = Some(sandbox_id.clone());
    user_settings.local = Some(true);
    if let Some(existing) = user_settings
        .sandboxes
        .iter_mut()
        .find(|s| s.sandbox.as_ref() == Some(&sandbox_id))
    {
        existing.last_used = Some(chrono::Utc::now().timestamp() as u64);
    } else {
        user_settings.sandboxes.push(SandboxRef {
            sandbox: Some(sandbox_id.clone()),
            key: None,
            last_used: Some(chrono::Utc::now().timestamp() as u64),
            local: Some(true),
        });
    }
    user_settings.save();
    Some(sandbox_id)
}

fn open_new_sandbox(commands: &mut Commands, sandbox_id: String) {
    commands.trigger(StandaloneBackendEvent(RequestSandboxFromBackend {
        sandbox_uid: sandbox_id,
        pairing_key: None,
    }));
}

fn report_failed_roll(commands: &mut Commands) {
    commands.trigger(ShowTransientUserMessage {
        text: "Could not roll a new sandbox, see the log for details".to_string(),
        special: None,
        keep_alive: None,
    });
}
