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

use std::io;

use ron::de::from_bytes;

use bevy::{
    asset::AssetLoader, input_focus::InputFocus, platform::collections::HashMap, prelude::*,
    text::FontSmoothing,
};
use bevy_simple_scroll_view::{ScrollTarget, ScrollView, ScrollableContent};
use bevy_ui_text_input::{
    TextInputBuffer, TextInputMode, TextInputNode, TextInputPrompt, TextInputQueue,
    actions::{TextInputAction, TextInputEdit},
};
use serde::Deserialize;

use crate::{
    shared::widgets::{
        buttons::MenuButtonEffects,
        cursor::TooltipOnHover,
        modal::{AutoCompleteInput, DiscreteAppState, ModalWindow},
    },
    vtt::sync::EventContext,
};

use super::{SpawnToken, SpawnTokenFromLibrary, Token};

pub struct TokensLibraryPlugin;
impl Plugin for TokensLibraryPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<TokenTemplates>()
            .init_asset_loader::<TokenTemplatesAssetLoader>()
            .add_systems(Startup, setup)
            .add_systems(
                Update,
                handle_library_filter_input.run_if(in_state(DiscreteAppState::Modal)),
            )
            .add_observer(on_spawn_token_from_library);
    }
}

#[derive(Resource)]
pub struct TokenLibrary {
    pub last_spawned: Option<TokenTemplate>,
    pub token_templates_handle: Handle<TokenTemplates>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TokenTemplate {
    pub token_name: String,
    pub light_radius: f32,
    pub token_size: f32,
    pub player_enabled: bool,
    pub rotation: f32,
    pub tags: Vec<String>,
}

#[derive(Asset, TypePath, Debug, Deserialize)]
pub struct TokenTemplates {
    pub templates: HashMap<String, TokenTemplate>,
}

impl TokenTemplates {
    pub fn grouped_tokens(&self) -> Vec<(String, Vec<String>)> {
        use std::collections::BTreeMap;

        let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();

        for (k, t) in &self.templates {
            let group = t
                .tags
                .first()
                .cloned()
                .unwrap_or_else(|| "Unsorted".to_string());
            grouped.entry(group).or_default().push(k.to_string());
        }

        for names in grouped.values_mut() {
            names.sort_unstable();
        }

        grouped.into_iter().collect()
    }

    pub fn tokens_by_tag(&self) -> HashMap<String, Vec<String>> {
        let mut tokens_by_tags: HashMap<String, Vec<String>> = HashMap::new();

        for (k, t) in &self.templates {
            for tag in &t.tags {
                tokens_by_tags
                    .entry(tag.clone())
                    .or_default()
                    .push(k.clone());
            }
        }

        tokens_by_tags
    }

    fn from_bytes(
        bytes: Vec<u8>,
        _load_context: &mut bevy::asset::LoadContext<'_>,
    ) -> Result<Self, io::Error> {
        let tokens_library: TokenTemplates =
            from_bytes(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok(tokens_library)
    }
}

#[derive(Component)]
pub struct LibraryTokensList;

#[derive(Component)]
pub struct LibraryFilterInput;

#[derive(Component)]
pub struct LibraryTagsContainer;

#[derive(Component)]
pub struct LibraryLastAddedTagChip(Vec<Entity>);

#[derive(Component)]
pub struct LibraryActiveTag(pub String);

#[derive(Component)]
pub struct LibraryTokenItem(pub String);

pub fn setup(mut commands: Commands, asset_server: Res<AssetServer>) {
    let token_templates_handle: Handle<TokenTemplates> = asset_server.load("tokens.ron");
    commands.insert_resource(TokenLibrary {
        last_spawned: None,
        token_templates_handle,
    });
}

pub fn on_spawn_token_from_library(
    trigger: On<SpawnTokenFromLibrary>,
    mut next_state: ResMut<NextState<DiscreteAppState>>,
    mut commands: Commands,
    library: Res<TokenLibrary>,
    asset_server: Res<AssetServer>,
    templates: Res<Assets<TokenTemplates>>,
) {
    let Some(templates) = templates.get(&library.token_templates_handle) else {
        return;
    };
    next_state.set(DiscreteAppState::Modal);

    let tokens = templates.grouped_tokens();
    let tags: Vec<String> = templates
        .tokens_by_tag()
        .keys()
        .map(|v| v.clone())
        .collect();

    commands
        .spawn((
            Name::new("TokensLibraryWindow"),
            ModalWindow,
            Node {
                position_type: PositionType::Absolute,
                justify_self: JustifySelf::Center,
                align_self: AlignSelf::Center,
                width: Val::Percent(80.0),
                height: Val::Percent(80.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(30.0)),
                ..default()
            },
            BorderRadius::all(Val::Percent(3.0)),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            BackgroundColor(Srgba::new(1.0, 1.0, 1.0, 0.5).into()),
            ZIndex(999),
        ))
        .with_children(|c| {
            let mut top_row = c.spawn((
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.4)),
                BorderRadius::all(Val::Px(5.0)),
                Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    align_items: AlignItems::Center,
                    width: Val::Percent(100.0),
                    min_height: Val::Px(50.0),
                    margin: UiRect::bottom(Val::Px(16.0)),
                    padding: UiRect::left(Val::Px(10.0)),
                    ..default()
                },
            ));
            top_row.with_children(|c| {
                c.spawn((
                    LibraryTagsContainer,
                    Node {
                        flex_direction: FlexDirection::RowReverse,
                        ..default()
                    },
                ));
                let filter_input_entity = c
                    .spawn((
                        LibraryFilterInput,
                        AutoCompleteInput(tags),
                        TextColor(Color::srgb_u8(52, 52, 52)),
                        TextInputPrompt {
                            text: "Filter tokens...".to_string(),
                            color: Some(Color::srgba(0.0, 0.0, 0.0, 0.2)),
                            ..Default::default()
                        },
                        TextInputNode {
                            clear_on_submit: false,
                            mode: TextInputMode::SingleLine,
                            ..default()
                        },
                        TextFont {
                            font: asset_server.load("fonts/FiraSans-Regular.ttf"),
                            font_size: 20.0,
                            font_smoothing: FontSmoothing::AntiAliased,
                            ..default()
                        },
                        Node {
                            flex_grow: 1.0,
                            height: Val::Px(26.0),
                            ..default()
                        },
                        Pickable {
                            is_hoverable: true,
                            should_block_lower: false,
                        },
                    ))
                    .id();

                c.commands()
                    .insert_resource(InputFocus(Some(filter_input_entity)));
            });
            c.spawn((
                Node {
                    justify_self: JustifySelf::Center,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    overflow: Overflow::hidden_y(),
                    ..default()
                },
                ScrollView {
                    scroll_speed: 3000.0,
                },
            ))
            .with_children(|c| {
                c.spawn((
                    LibraryTokensList,
                    ScrollableContent::default(),
                    Node {
                        position_type: PositionType::Absolute,
                        flex_wrap: FlexWrap::Wrap,
                        ..default()
                    },
                ))
                .with_children(|c| {
                    for group in tokens.iter() {
                        c.spawn((
                            Name::new("TokenGroup"),
                            Node {
                                width: Val::VMax(80.0),
                                height: Val::Px(1.0),
                                ..Default::default()
                            },
                        ));
                        for token in group.1.iter() {
                            let pos = trigger.event().pos;
                            let token = token.to_string();
                            c.spawn((
                        LibraryTokenItem(token.clone()),
                        Node {
                            width: Val::Px(150.0),
                            height: Val::Px(150.0),
                            ..Default::default()
                        },
                    ))
                    .with_child((
                        ImageNode {
                            image: asset_server
                                .load(format!("tokens/thumbnails/{}.png", token)),
                            ..default()
                        },
                        Pickable {
                            should_block_lower: false,
                            is_hoverable: false,
                        },
                    ))
                    .menu_button_hover_effect()
                    .tooltip_on_hover(&token, 1.0)
                    .observe(
                        move |_trigger: On<Pointer<Click>>,
                              mut commands: Commands,
                              templates: Res<Assets<TokenTemplates>>,
                              mut library: ResMut<TokenLibrary>,
                              mut next_state: ResMut<NextState<DiscreteAppState>>| {
                            let Some(templates_library) =
                                templates.get(&library.token_templates_handle)
                            else {
                                return;
                            };
                            if let Some(token_template) =
                                templates_library.templates.get(&token)
                            {
                                library.last_spawned = Some(token_template.clone());
                                next_state.set(DiscreteAppState::Normal);
                                commands.trigger(EventContext::from(SpawnToken {
                                    token: Token::from_template(token_template),
                                    transform: Transform::from_scale(Vec3::splat(1.0))
                                        .with_translation(pos),
                                }));
                            }
                        },
                    );
                        }
                    }
                });
            });
        });
}

pub fn handle_library_filter_input(
    mut commands: Commands,
    keyboard: Res<ButtonInput<KeyCode>>,
    asset_server: Res<AssetServer>,
    library: Res<TokenLibrary>,
    templates: Res<Assets<TokenTemplates>>,
    mut filter_field: Single<
        (Entity, &TextInputBuffer, &mut TextInputQueue),
        With<LibraryFilterInput>,
    >,
    searchbar: Single<(Entity, Option<&LibraryLastAddedTagChip>), With<LibraryTagsContainer>>,
    tag_chips: Query<&LibraryActiveTag>,
    mut shown_tokens: Query<(&mut Node, &LibraryTokenItem)>,
    shown_list: Single<Entity, With<LibraryTokensList>>,
) {
    let (filter_entity, buffer, queue) = &mut *filter_field;
    let (top_row, maybe_last_added_chip) = *searchbar;

    let Some(templates) = templates.get(&library.token_templates_handle) else {
        return;
    };

    let typed = buffer.get_text();
    let typed_lower = typed.to_lowercase();

    // --------------------------------------------------------------------------
    // Clear tag chips
    if keyboard.just_pressed(KeyCode::Backspace) && typed.is_empty() {
        if let Some(last_added_chip) = maybe_last_added_chip {
            let mut items = last_added_chip.0.clone();
            if let Some(e) = items.pop() {
                commands.entity(e).try_despawn();
                commands
                    .entity(top_row)
                    .try_insert(LibraryLastAddedTagChip(items));
            }
        }
    }
    // --------------------------------------------------------------------------
    // Add tag chips
    let tokens = templates.tokens_by_tag();
    if keyboard.just_pressed(KeyCode::Tab) && !typed.is_empty() {
        let exact = tokens.keys().find(|t| t.to_lowercase() == typed_lower);

        if let Some(tag_name) = exact {
            let tag_name = tag_name.clone();
            let already = tag_chips.iter().any(|c| c.0 == tag_name);
            if !already {
                let chip = spawn_tag_chip(
                    &mut commands,
                    &asset_server,
                    top_row,
                    *filter_entity,
                    &tag_name,
                );
                commands.entity(top_row).try_insert(LibraryLastAddedTagChip(
                    if let Some(last_added_chip) = maybe_last_added_chip {
                        let mut updated_chips = last_added_chip.0.clone();
                        updated_chips.push(chip);
                        updated_chips
                    } else {
                        vec![chip]
                    },
                ));
                commands
                    .entity(*shown_list)
                    .try_insert(ScrollTarget::from_value(0.0, 0.0, false));
            }
            queue.add(TextInputAction::Edit(TextInputEdit::SelectAll));
            queue.add(TextInputAction::Edit(TextInputEdit::Paste(String::new())));
        }
    }

    // --------------------------------------------------------------------------
    // Filtering
    let active_tags: Vec<String> = tag_chips.iter().map(|c| c.0.clone()).collect();

    for (mut e, item) in shown_tokens.iter_mut() {
        let name_lower = item.0.to_lowercase();
        let matched = if !active_tags.is_empty() {
            active_tags.iter().any(|tag| {
                tokens
                    .get(tag)
                    .unwrap()
                    .iter()
                    .any(|v| name_lower.contains(&v.to_lowercase()))
            })
        } else {
            true
        };
        if matched {
            e.display = Display::Flex;
        } else {
            e.display = Display::None;
        }
    }
}

fn spawn_tag_chip(
    commands: &mut Commands,
    asset_server: &Res<AssetServer>,
    top_row: Entity,
    filter_input: Entity,
    tag_name: &str,
) -> Entity {
    let tag = tag_name.to_string();
    let chip = commands
        .spawn((
            LibraryActiveTag(tag.clone()),
            Node {
                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                margin: UiRect::right(Val::Px(6.0)),
                align_items: AlignItems::Center,
                height: Val::Px(28.0),
                ..default()
            },
            BorderRadius::all(Val::Px(4.0)),
            BackgroundColor(Srgba::new(0.0, 0.0, 0.0, 0.9).into()),
            Pickable {
                is_hoverable: true,
                should_block_lower: true,
            },
        ))
        .with_child((
            Text::new(tag.clone()),
            TextFont {
                font: asset_server.load("fonts/FiraSans-Regular.ttf"),
                font_size: 18.0,
                font_smoothing: FontSmoothing::AntiAliased,
                ..default()
            },
            TextColor(Color::WHITE),
            Pickable {
                is_hoverable: false,
                should_block_lower: false,
            },
        ))
        .observe(move |trigger: On<Pointer<Click>>, mut commands: Commands| {
            commands.entity(trigger.entity).despawn();
        })
        .id();

    commands.entity(top_row).insert_children(0, &[chip]);

    commands.insert_resource(InputFocus(Some(filter_input)));
    chip
}

#[derive(Default)]
struct TokenTemplatesAssetLoader;

impl AssetLoader for TokenTemplatesAssetLoader {
    type Asset = TokenTemplates;
    type Settings = ();
    type Error = std::io::Error;
    async fn load(
        &self,
        reader: &mut dyn bevy::asset::io::Reader,
        _settings: &(),
        mut load_context: &mut bevy::asset::LoadContext<'_>,
    ) -> Result<Self::Asset, std::io::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(TokenTemplates::from_bytes(bytes, &mut load_context)?)
    }
}
