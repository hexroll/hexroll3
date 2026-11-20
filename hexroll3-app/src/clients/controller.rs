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

use std::{path::PathBuf, time::Duration};

use bevy_tweening::{Tween, lens::TransformScaleLens};
use serde::{Deserialize, Serialize};

use bevy::{prelude::*, window::PrimaryWindow};
use serde_json::Value;

use crate::{
    battlemaps::{
        BattleMapConstructs, BattlemapFeatureUtils, BattlemapParams, GhostLayer, GhostRequest,
        RequestCityOrTownFromBackend, RequestDungeonFromBackend, RequestVillageFromBackend,
        SpawnCaveMap, SpawnCityMap, SpawnDungeonMap, SpawnVillageMap,
    },
    content::{
        ContentMode, ContentPageModel, ContentSpoilersMarker, EditableAttributeParams,
        EntityRenderingCompleted, RenameSandboxEntity, ScrollToAnchor,
        context::{ContentContext, Spoilers},
    },
    hexmap::{
        HexMapJson, HexState, MapMessage,
        elements::{
            AppendSandboxEntity, FetchEntityFromStorage, HexEntity, HexEntityCallbacks,
            HexMapData, HexMarkerEntity, HexRevealPattern, HexToInvalidateMarker,
            HexToInvalidatePostLoadMarker, RemoveSandboxEntity, y_inverted_hexmap_layout,
        },
        reveal_hex, update_hex_map_tiles,
    },
    hud::ShowTransientUserMessage,
    shared::{
        asynchttp::{ApiHandler, AsyncBackendTasks},
        camera::{GimbalshotCameraMovement, GimbalshotCoords},
        layers::HEIGHT_OF_HEX_MARKER,
        settings::{AppSettings, CONFIG_DIR, UserSettings},
        vtt::{HexMapMode, HexRevealState, LoadVttState, VttData, VttSessionType},
        widgets::{
            buttons::{ToggleButtonSwitcherEx, ToggleResourceWrapper},
            cursor::CursorController,
        },
    },
    tokens::Token,
    vtt::sync::{Chunkomatic, SyncMapForPeers},
};

use super::{
    NodeBackendEvent, RemoteBackendEvent, StandaloneBackendEvent,
    model::{FetchEntityReason, RerollEntity, SandboxMode, SearchResponse},
    standalone::{RemoveResponse, StandaloneSandbox},
};

pub struct ApiControllerPlugin;

impl Plugin for ApiControllerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DeferredMapRequest>()
            .add_observer(on_render_entity_completed)
            .add_observer(backend_router::<RequestSandboxFromBackend>)
            .add_observer(backend_router::<FetchEntityFromStorage>)
            .add_observer(backend_router::<AppendSandboxEntity>)
            .add_observer(backend_router::<RemoveSandboxEntity>)
            .add_observer(backend_router::<RequestMapFromBackend>)
            .add_observer(backend_router::<LoadVttState>)
            .add_observer(backend_router::<RequestDungeonFromBackend>)
            .add_observer(backend_router::<RequestCityOrTownFromBackend>)
            .add_observer(backend_router::<RequestVillageFromBackend>)
            .add_observer(backend_router::<RerollEntity>)
            .add_observer(backend_router::<RequestMapFromBackend>)
            .add_observer(backend_router::<SearchEntitiesInBackend>)
            .add_observer(backend_router::<SearchBookmarksInBackend>)
            .add_observer(backend_router::<RenameSandboxEntity>)
            .add_observer(backend_router::<PerformHexMapActionInBackend>)
            // ---------------------------------------------------------------------------------------------
            // API request and response handlers
            // ---------------------------------------------------------------------------------------------
            // Get sandbox 
            .register_api_callback::<_, String, Option<String>>(receive_sandbox)
            // Join VTT
            .register_api_callback::<_, String, VttSessionResponse>(receive_vtt_session)
            // Get entity content page 
            .register_api_callback::<_, String, (ContentPageModel, FetchEntityReason, Option<String>)>(receive_hex)
            // Roll a new feature
            .register_api_callback::<_, String, AppendResponse>(receive_appended_feature)
            // Rename a sandbox entity
            .register_api_callback::<_, String, RenamingResponse>(receive_renaming_result)
            // Get sandbox hexmap
            .register_api_callback::<_, String, (Option<HexMapData>, PostMapLoadedOp, Option<HexMapJson>)>(receive_hex_map)
            // Get battlemaps
            .register_api_callback::<_, (String, Entity, BattlemapRequestType), (BattleMapConstructs, String)>(
                receive_battlemaps_data.after(update_hex_map_tiles),
            )
            // Reroll an entity
            .register_api_callback::<_, String, (bool, String, Option<hexx::Hex>)>(receive_reroll_response)
            // Search
            .register_api_callback::<_, String, SearchResponse>(receive_search_results)
            // Hex Map Action
            .register_api_callback::<_, (String,String), String>(receive_hex_action_results)
            // Remove entity
            .register_api_callback::<_, String, RemoveResponse>(receive_remove_entity_results)
            // ---------------------------------------------------------------------------------------------
            // <--
            ;
    }
}

// ---------------------------------------------------------------------------------------------------------
#[derive(Event, Default, Clone)]
pub struct RequestSandboxFromBackend {
    pub sandbox_uid: String,
    pub pairing_key: Option<String>,
}

pub fn receive_sandbox(
    mut commands: Commands,
    mut http_tasks: ResMut<AsyncBackendTasks<String, Option<String>>>,
) {
    http_tasks.poll_responses(|uid, data| {
        if let Some(ret) = data {
            if let Some(data) = ret {
                commands.trigger(RequestMapResult::Loaded(uid.clone(), Some(data)));
                commands.remove_resource::<StandaloneSandbox>();
            } else {
                commands.trigger(RequestMapResult::Failed);
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------------------
#[derive(Event, Default)]
pub struct RequestVttSessionFromBackend {
    pub sandbox_uid: String,
    pub node_name: String,
}

pub struct VttSessionResponse {
    pub node_name: String,
}

pub fn receive_vtt_session(
    mut commands: Commands,
    mut http_tasks: ResMut<AsyncBackendTasks<String, VttSessionResponse>>,
) {
    http_tasks.poll_responses(|uid, data| {
        if let Some(data) = data {
            commands.trigger(RequestMapResult::Joined(
                uid.clone(),
                data.node_name.clone(),
            ));
        }
    });
}

#[derive(Default, Clone, Event)]
pub struct PostMapLoadedOpPrefix {
    pub post_map_op: PostMapLoadedOp,
}

#[derive(Default, Clone, PartialEq, Event)]
pub enum PostMapLoadedOp {
    #[default]
    None,
    Initialize(SandboxMode),
    InvalidateVisible(Option<String>),
    FetchEntity(String),
}

// ---------------------------------------------------------------------------------------------------------
#[derive(Event, Clone, Default)]
pub struct RequestMapFromBackend {
    pub post_map_loaded_op: PostMapLoadedOp,
}

#[derive(Resource, Default)]
pub struct DeferredMapRequest {
    deferred: Option<PostMapLoadedOp>,
    reissued: Option<PostMapLoadedOp>,
}

impl DeferredMapRequest {
    pub fn defer(&mut self, post_map_loaded_op: PostMapLoadedOp) {
        if self.deferred.is_none() {
            self.deferred = Some(post_map_loaded_op);
        }
    }

    fn take_reissue(
        &mut self,
        completed_op: Option<&PostMapLoadedOp>,
    ) -> Option<PostMapLoadedOp> {
        let post_map_loaded_op = self.deferred.take()?;
        if completed_op == Some(&post_map_loaded_op) {
            debug!("Deferred map request already covered by the one that completed");
            return None;
        }
        self.reissued = Some(post_map_loaded_op.clone());
        Some(post_map_loaded_op)
    }

    /// True once for a re-issued request, whose prefix already ran when it was refused.
    pub fn consume_reissue(&mut self, post_map_loaded_op: &PostMapLoadedOp) -> bool {
        if self.reissued.as_ref() == Some(post_map_loaded_op) {
            self.reissued = None;
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------------------------------------------------
#[derive(Event, PartialEq)]
pub enum RequestMapResult {
    Loaded(String /* Sandbox Id */, Option<String> /* Key */),
    Joined(String /* Sandbox Id */, String /* Node name */),
    Failed,
}

pub fn receive_hex_map(
    mut commands: Commands,
    mut http_tasks: ResMut<
        AsyncBackendTasks<String, (Option<HexMapData>, PostMapLoadedOp, Option<HexMapJson>)>,
    >,
    callbacks: Res<HexEntityCallbacks>,
    vtt_data: ResMut<crate::shared::vtt::VttData>,
    user_settings: Res<UserSettings>,
    invalidate: Query<(Entity, &HexToInvalidatePostLoadMarker)>,
    mut deferred_map_request: ResMut<DeferredMapRequest>,
) {
    let mut request_completed = false;
    let mut completed_op: Option<PostMapLoadedOp> = None;
    http_tasks.poll_responses(|_, data| {
        request_completed = true;
        if let Some((data, post_map_loaded_op, json_obj)) = data {
            completed_op = Some(post_map_loaded_op.clone());
            if let Some(mut data) = data {
                // FIXME: condition this to when vtt is actually connected as well
                if user_settings.local.unwrap_or(false) {
                    if vtt_data.mode.is_referee() {
                        if json_obj.is_some() {
                            data.cache = json_obj.clone();
                        } else {
                            debug!("WHY?!");
                        }

                        let raw = serde_json::to_string(&json_obj.unwrap())
                            .expect("Failed to convert JSON object to string");

                        let content_hash = {
                            use std::hash::{DefaultHasher, Hash, Hasher};
                            let mut h = DefaultHasher::new();
                            raw.hash(&mut h);
                            h.finish()
                        };
                        let chunkomatic = Chunkomatic::from_string(raw);
                        chunkomatic.chunkify(|chunk, chunk_index, total_chunks| {
                            commands.trigger(crate::vtt::sync::SyncMapForPeers(
                                crate::hexmap::MapMessage::Cache(
                                    crate::hexmap::MapMessageCacheType::ChunkedHexMap(
                                        crate::hexmap::ChunkedMap {
                                            chunk: chunk.to_string(),
                                            part: chunk_index + 1,
                                            total: total_chunks,
                                            hash: content_hash,
                                        },
                                    ),
                                ),
                            ));
                        });
                    }
                }
                let maybe_hex = if vtt_data.is_solo() && vtt_data.revealed.is_empty() {
                    data.hexes
                        .iter()
                        .next()
                        .map(|(hex, phex)| (*hex, phex.uid.clone()))
                } else {
                    None
                };
                for (e, hex_to_invalidate) in invalidate.iter() {
                    if post_map_loaded_op != PostMapLoadedOp::InvalidateVisible(None) {
                        data.force_refresh.push(hex_to_invalidate.0);
                    }
                    commands.entity(e).try_despawn();
                }
                commands.insert_resource(data);
                commands.run_system(callbacks.invalidate);
                commands.trigger(post_map_loaded_op);

                if let Some((hex, uid)) = maybe_hex {
                    commands.run_system_cached_with(reveal_hex, hex);
                    commands.trigger(FetchEntityFromStorage {
                        uid: uid.clone(),
                        anchor: None,
                        why: FetchEntityReason::SystemNavigation,
                    });
                }
            }
        }
    });
    if request_completed
        && let Some(post_map_loaded_op) =
            deferred_map_request.take_reissue(completed_op.as_ref())
    {
        debug!("Re-issuing the map request that was refused as a duplicate");
        commands.trigger(RequestMapFromBackend { post_map_loaded_op });
    }
}

// ---------------------------------------------------------------------------------------------------------
pub fn receive_hex(
    mut commands: Commands,
    mut http_tasks: ResMut<
        AsyncBackendTasks<String, (ContentPageModel, FetchEntityReason, Option<String>)>,
    >,
    window: Single<Entity, With<PrimaryWindow>>,
    mut cursor_controller: ResMut<CursorController>,
    mut marker: Single<&mut Transform, With<HexMarkerEntity>>,
    map_data: Res<HexMapData>,
) {
    http_tasks.poll_responses(|uid, ret| {
        if let Some((data, why, anchor)) = ret {
            commands.trigger(RenderEntityContent {
                uid: uid.to_string(),
                data,
                anchor,
                why,
            });
            let layout = y_inverted_hexmap_layout();
            if let Some(hex_coords) = map_data.coords.get(uid) {
                let pos = layout.hex_to_world_pos(*hex_coords);
                marker.translation.x = pos.x;
                marker.translation.z = pos.y;
                marker.translation.y = HEIGHT_OF_HEX_MARKER;
            }
        } else {
            cursor_controller.done(&mut commands, *window);
        }
    });
}

// ---------------------------------------------------------------------------------------------------------
pub struct RenamingResponse(pub String, pub EditableAttributeParams);

pub fn receive_renaming_result(
    mut commands: Commands,
    mut http_tasks: ResMut<AsyncBackendTasks<String, RenamingResponse>>,
) {
    http_tasks.poll_responses(|_, data| {
        if let Some(data) = data {
            if data.1.is_a_map_label {
                commands.trigger(RequestMapFromBackend {
                    post_map_loaded_op: PostMapLoadedOp::FetchEntity(data.0),
                });
            } else {
                commands.trigger(FetchEntityFromStorage {
                    uid: data.0,
                    anchor: data.1.attr_entity.clone(),
                    why: FetchEntityReason::Refresh,
                });
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------------------
#[derive(Debug)]
pub enum AppendResponse {
    MapScopeEntity(String, Option<String>),
    HexScopeEntity(String, hexx::Hex, Option<String>),
    Failed(String),
    Unknown,
}

pub fn receive_appended_feature(
    mut commands: Commands,
    mut http_tasks: ResMut<AsyncBackendTasks<String, AppendResponse>>,
    content_mode: Res<State<ContentMode>>,
    window: Single<Entity, With<PrimaryWindow>>,
    mut cursor_controller: ResMut<CursorController>,
    mut vtt_data: ResMut<VttData>,
) {
    http_tasks.poll_responses(|_, data| {
        cursor_controller.done(&mut commands, *window);
        let Some(data) = data else {
            return;
        };
        if let AppendResponse::Failed(message) = data {
            commands.trigger(ShowTransientUserMessage {
                text: message,
                special: None,
                keep_alive: None,
            });
            return;
        }
        match data {
            AppendResponse::MapScopeEntity(uid, fetch_uid) => {
                commands.trigger(RequestMapFromBackend {
                    post_map_loaded_op: PostMapLoadedOp::InvalidateVisible(
                        if content_mode.get() == &ContentMode::SplitScreen {
                            Some(fetch_uid.unwrap_or(uid.to_string()))
                        } else {
                            None
                        },
                    ),
                });
            }
            AppendResponse::HexScopeEntity(uid, hex_coords, fetch_uid) => {
                commands.spawn(HexToInvalidatePostLoadMarker(hex_coords));
                // NOTE: Oceans have a special care here. If we have just
                // materialized a previously revealed ocean hex, we must
                // upgrade it to a standard hex and refresh any VTT peers.
                if vtt_data.ocean_upgrade(&hex_coords) {
                    commands.trigger(SyncMapForPeers(MapMessage::HexStateChange(HexState {
                        coords: hex_coords,
                        is_ocean: false,
                        state: Some(HexRevealState::Full(Some(0))),
                    })));
                }
                commands.trigger(RequestMapFromBackend {
                    post_map_loaded_op: PostMapLoadedOp::FetchEntity(
                        fetch_uid.unwrap_or(uid.to_string()),
                    ),
                });
            }
            _ => {}
        }
        commands.trigger(SyncMapForPeers(MapMessage::ReloadMap(None)));
    });
}

#[derive(Eq, PartialEq, Hash)]
pub enum BattlemapRequestType {
    DungeonMap(BattlemapParams),
    CityMap(BattlemapParams),
    VillageMap(BattlemapParams),
}

impl BattlemapRequestType {
    pub fn params(&self) -> BattlemapParams {
        match self {
            BattlemapRequestType::DungeonMap(params) => params.clone(),
            BattlemapRequestType::CityMap(params) => params.clone(),
            BattlemapRequestType::VillageMap(params) => params.clone(),
        }
    }
    pub fn is_ghost(&self) -> bool {
        match self {
            BattlemapRequestType::DungeonMap(params) => params.is_ghost,
            BattlemapRequestType::CityMap(params) => params.is_ghost,
            BattlemapRequestType::VillageMap(params) => params.is_ghost,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
fn receive_battlemaps_data(
    mut commands: Commands,
    mut my_tasks: ResMut<
        AsyncBackendTasks<
            (String, Entity, BattlemapRequestType),
            (BattleMapConstructs, String),
        >,
    >,
    mut cache: ResMut<crate::hexmap::elements::HexMapCache>,
    vtt_data: Res<crate::shared::vtt::VttData>,
    user_settings: Res<UserSettings>,
) {
    my_tasks.poll_responses(|key, data| {
        if let Some(data) = data
            && !data.1.is_empty()
        {
            let raw_json = data.1.clone();
            on_ingest_battlemap_data(key, data, &mut commands, cache.as_mut());

            // FIXME: condition this to when vtt is actually connected
            if vtt_data.mode.is_referee() && user_settings.local.unwrap_or(false) {
                let content_hash = {
                    use std::hash::{DefaultHasher, Hash, Hasher};
                    let mut h = DefaultHasher::new();
                    raw_json.hash(&mut h);
                    h.finish()
                };
                let chunkomatic = Chunkomatic::from_string(raw_json);
                chunkomatic.chunkify(|chunk, chunk_index, total_chunks| {
                    commands.trigger(crate::vtt::sync::SyncMapForPeers(
                        crate::hexmap::MapMessage::Cache(
                            crate::hexmap::MapMessageCacheType::ChunkedBattleMap(
                                key.0.clone(),
                                crate::hexmap::ChunkedMap {
                                    chunk: chunk.to_string(),
                                    part: chunk_index + 1,
                                    total: total_chunks,
                                    hash: content_hash,
                                },
                            ),
                        ),
                    ));
                });
            }
        } else {
            // NOTE: Seems like fetching a battlemap failed.
            // By removing the SubMapMarker the battlemaps module will attempt another fetch.
            error!("error in battlemap map for {}", key.0);
            let (_, entity, _) = key;
            commands.entity(*entity).reset_battlemap_loading_state();
        }
    });
}

// ---------------------------------------------------------------------------------------------------------
pub fn receive_reroll_response(
    mut commands: Commands,
    mut http_tasks: ResMut<AsyncBackendTasks<String, (bool, String, Option<hexx::Hex>)>>,
    map_data: Res<HexMapData>,
    hexes: Query<(Entity, &HexEntity)>,
    mut content_stuff: ResMut<ContentContext>,
    mut cache: ResMut<crate::hexmap::elements::HexMapCache>,
    content_mode: Res<State<ContentMode>>,
) {
    http_tasks.poll_responses(|rerolled_uid, data| {
        if let Some((reload, data, maybe_coords)) = data {
            if let Ok(parsed_data) = serde_json::from_str::<Value>(&data) {
                if let Some(uid) = parsed_data.get("uuid").and_then(Value::as_str) {
                    if let Some(coords) = maybe_coords {
                        for (entity, hex) in hexes.iter() {
                            if hex.hex == coords {
                                let _tween = Tween::new(
                                    EaseFunction::QuarticIn,
                                    Duration::from_millis(500),
                                    TransformScaleLens {
                                        start: Vec3::splat(1.0),
                                        end: Vec3::splat(0.0),
                                    },
                                );
                                commands.entity(entity).insert(HexToInvalidateMarker);
                            }
                        }
                        commands.trigger(RequestMapFromBackend::default());
                        commands.trigger(SyncMapForPeers(MapMessage::ReloadMap(None)));
                    } else if reload {
                        // TODO: We are currently refreshing the entire map, but a better solution
                        // would be to detect only the relevant parts of the map that were impacted
                        // by the change (for example, all the neighboring hexes that had trails
                        // added to a new settlement)
                        commands.trigger(RequestMapFromBackend::default());

                        if let Some(current_hex_uid) = content_stuff.current_hex_uid.as_ref() {
                            if let Some(coords) = map_data.coords.get(current_hex_uid) {
                                cache.invalidate_json(current_hex_uid);

                                commands.trigger(SyncMapForPeers(MapMessage::ReloadMap(
                                    Some(current_hex_uid.clone()),
                                )));

                                for (entity, hex) in hexes.iter() {
                                    if hex.hex == *coords {
                                        // FIXME: should be done differently.
                                        // The Invalidation should be triggered from the RequestMapTrigger handler.
                                        // .with_completed_system(callbacks.invalidate);
                                        commands.entity(entity).insert(HexToInvalidateMarker);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(current_entity_uid) = content_stuff.current_entity_uid.clone()
                    {
                        if &current_entity_uid == rerolled_uid {
                            content_stuff.invalidate_last_history_entry();
                        }

                        if *content_mode == ContentMode::SplitScreen {
                            commands.trigger(FetchEntityFromStorage {
                                // NOTE: it might be that the following condition is redundant
                                // in case when we are not reloading means we never hit the
                                // if branch and only use the else.
                                uid: if &current_entity_uid == rerolled_uid {
                                    uid.to_string()
                                } else {
                                    current_entity_uid.clone()
                                },
                                anchor: None,
                                why: FetchEntityReason::SystemNavigation,
                            });
                        }
                    }
                } else {
                    error!("UID not found in reroll response");
                }
            } else {
                error!("Failed to parse reroll response JSON: {}", data);
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------------------
#[derive(Event, Clone)]
pub struct SearchEntitiesInBackend {
    pub query: String,
}

// ---------------------------------------------------------------------------------------------------------
#[derive(Event, Clone)]
pub struct SearchBookmarksInBackend {
    pub query: String,
}

pub fn receive_search_results(
    mut commands: Commands,
    mut http_tasks: ResMut<AsyncBackendTasks<String, SearchResponse>>,
) {
    http_tasks.poll_responses(|_, data| {
        if let Some(data) = data {
            commands.trigger(ShowSearchResults::from_response(data));
        }
    });
}

// ---------------------------------------------------------------------------------------------------------
#[derive(Event, Default, Clone)]
pub struct PerformHexMapActionInBackend {
    pub uid: String,
    pub action: String,
    pub topic: Option<String>,
}

pub fn receive_hex_action_results(
    mut commands: Commands,
    mut http_tasks: ResMut<AsyncBackendTasks<(String, String), String>>,
    window: Single<Entity, With<PrimaryWindow>>,
    mut cursor_controller: ResMut<CursorController>,
) {
    http_tasks.poll_responses(|key, data| {
        if data.is_some() {
            commands.trigger(RequestMapFromBackend {
                post_map_loaded_op: PostMapLoadedOp::InvalidateVisible(None),
            });
            commands.trigger(SyncMapForPeers(MapMessage::ReloadMap(Some(key.1.clone()))));
        }
        cursor_controller.done(&mut commands, *window);
    });
}

pub fn receive_remove_entity_results(
    mut commands: Commands,
    mut http_tasks: ResMut<AsyncBackendTasks<String, RemoveResponse>>,
    window: Single<Entity, With<PrimaryWindow>>,
    mut cursor_controller: ResMut<CursorController>,
    mut content_context: ResMut<ContentContext>,
) {
    http_tasks.poll_responses(|_key, data| {
        if data.is_some() {
            commands.trigger(RequestMapFromBackend {
                post_map_loaded_op: PostMapLoadedOp::InvalidateVisible(None),
            });
            commands.trigger(SyncMapForPeers(MapMessage::ReloadMap(None)));

            if let Some(parent_id) = &data.as_ref().unwrap().maybe_parent_id {
                commands.trigger(FetchEntityFromStorage {
                    uid: parent_id.clone(),
                    anchor: None,
                    why: FetchEntityReason::Refresh,
                });
            }
            data.unwrap().history_to_invalidate.iter().for_each(|v| {
                content_context.invalidate_history_entry(v);
            });
        }
        cursor_controller.done(&mut commands, *window);
    });
}

#[derive(Event)]
pub struct RenderEntityContent {
    pub uid: String,
    pub data: ContentPageModel,
    pub anchor: Option<String>,
    pub why: FetchEntityReason,
}

pub fn on_render_entity_completed(
    trigger: On<EntityRenderingCompleted>,
    mut commands: Commands,
    map: Res<HexMapData>,
    mut content_stuff: ResMut<ContentContext>,
    vtt_data: Res<VttData>,
    ghost_layers_to_despawn: Query<Entity, With<GhostLayer>>,
) {
    if trigger.fetch_reason == FetchEntityReason::TokenMovement {
        return;
    }
    for ghost_entity in ghost_layers_to_despawn.iter() {
        commands.entity(ghost_entity).try_despawn();
    }
    if let Some(coords) = &trigger.map_coords {
        content_stuff.current_hex_uid = Some(coords.hex.clone());

        if let Some(hex_uid) = &content_stuff.current_hex_uid {
            if let Some(hex_coords) = map.coords.get(hex_uid) {
                let shown_layer =
                    if let Some(revealed_state) = vtt_data.revealed.get(hex_coords) {
                        match revealed_state {
                            HexRevealState::Unrevealed(Some(layer)) => *layer,
                            HexRevealState::Partial(Some(layer)) => *layer,
                            HexRevealState::Full(Some(layer)) => *layer,
                            _ => {
                                if vtt_data.is_solo() {
                                    0
                                } else {
                                    1
                                }
                            }
                        }
                    } else {
                        1
                    };
                let mut adjusted_coords = coords.clone();
                if coords.layer > 0 && coords.layer as u32 != shown_layer {
                    commands.spawn(GhostRequest {
                        hex_uid: hex_uid.clone(),
                        entity_uid: trigger.uid.clone(),
                        layer: coords.layer,
                    });
                    adjusted_coords.zoom = adjusted_coords.zoom.map(|z| z + 1);
                }
                commands.trigger(GimbalshotCameraMovement {
                    coords: GimbalshotCoords::Hex(
                        adjusted_coords.clone(),
                        coords.layer as usize,
                    ),
                });
            } else {
                if let Some((x, y)) = map.region_uid_to_pos_and_scale.get(&trigger.uid) {
                    commands.trigger(GimbalshotCameraMovement {
                        coords: GimbalshotCoords::Direct { pos: *x, scale: *y },
                    });
                }
            }
        }
    } else {
        if let Some(coord) = map.coords.get(&trigger.uid) {
            content_stuff.current_hex_uid = Some(trigger.uid.clone());
            if let Some(entity) = map.hexes.get(coord) {
                commands.trigger(GimbalshotCameraMovement {
                    coords: GimbalshotCoords::Hex(
                        crate::shared::camera::MapCoords {
                            hex: entity.uid.clone(),
                            x: 0.0,
                            y: 0.0,
                            layer: 0,
                            zoom: None,
                        },
                        0,
                    ),
                });
            }
        }
    }

    if let Some(anchor) = &trigger.anchor {
        commands.trigger(ScrollToAnchor {
            anchor: anchor.clone(),
        });
    }
}

pub fn on_ingest_battlemap_data(
    key: &(String, Entity, BattlemapRequestType),
    data: (BattleMapConstructs, String),
    commands: &mut Commands,
    cache: &mut crate::hexmap::elements::HexMapCache,
) {
    if !key.2.is_ghost() {
        if let Ok(mut entity) = commands.get_entity(key.1) {
            entity.mark_battlemap_has_valid_state();
        }
    }
    match data.0 {
        BattleMapConstructs::Dungeon(dungeon_map_constructs) => {
            cache.jsons.insert(key.0.clone(), data.1);
            commands.trigger(SpawnDungeonMap {
                hex: key.1,
                data: dungeon_map_constructs,
                params: key.2.params(),
            })
        }
        BattleMapConstructs::Cave(cave_map_constructs) => {
            cache.jsons.insert(key.0.clone(), data.1);
            commands.trigger(SpawnCaveMap {
                hex: key.1,
                data: cave_map_constructs,
                params: key.2.params(),
            })
        }
        BattleMapConstructs::City(city_map_constructs) => {
            cache.jsons.insert(key.0.clone(), data.1);
            commands.trigger(SpawnCityMap {
                hex: key.1,
                hex_uid: key.0.clone(),
                data: city_map_constructs,
            })
        }
        BattleMapConstructs::Village(village_map_constructs) => {
            cache.jsons.insert(key.0.clone(), data.1);
            commands.trigger(SpawnVillageMap {
                hex: key.1,
                hex_uid: key.0.clone(),
                data: village_map_constructs,
            })
        }
        _ => {}
    }
}

#[derive(Event)]
pub struct ShowSearchResults {
    pub search_response: SearchResponse,
}

impl ShowSearchResults {
    pub fn from_response(search_response: SearchResponse) -> Self {
        Self { search_response }
    }
}

#[derive(Serialize, Deserialize)]
pub struct TokenState {
    pub token: Token,
    pub transform: Transform,
}

#[derive(Serialize, Deserialize, Default)]
pub struct ClientState {
    pub settings: AppSettings,
    pub vtt: VttData,
    pub tokens: Vec<TokenState>,
}

impl ClientState {
    pub fn path(sandbox: &str) -> PathBuf {
        let config_dir = dirs::config_dir().expect("Unable to get config dir");
        let config_path = config_dir
            .join(CONFIG_DIR)
            .join(format!("vtt_{}.json", sandbox));
        config_path
    }
}

#[derive(Resource, PartialEq)]
pub enum VttStateApiController {
    Unloaded,
    Idle,
    Staged(Timer),
    Inhibited,
}

// ---------------------------------------------------------------------------------------------------------
pub fn backend_router<T>(
    trigger: On<T>,
    mut commands: Commands,
    user_settings: Res<UserSettings>,
    vtt_data: Res<VttData>,
) where
    T: Event + Clone,
{
    let e = trigger.event();
    if user_settings.local.unwrap_or(false) {
        if vtt_data.mode.is_referee() {
            commands.trigger(StandaloneBackendEvent(e.clone()));
        } else {
            commands.trigger(NodeBackendEvent(e.clone()));
        }
    } else {
        commands.trigger(RemoteBackendEvent(e.clone()));
    }
}

pub fn setup_solo_mode(
    mut commands: Commands,
    content_spoilers_entity: Query<Entity, With<ContentSpoilersMarker>>,
    spoilers: Res<ToggleResourceWrapper<Spoilers>>,
) {
    let mut vtt_data = VttData::default();
    vtt_data.mode = HexMapMode::RefereeAsPlayer;
    vtt_data.session_type = Some(VttSessionType::Solo);
    commands.insert_resource(vtt_data);
    commands.insert_resource(ToggleResourceWrapper {
        value: HexRevealPattern::Solo,
    });

    if content_spoilers_entity.is_empty() {
        commands.insert_resource(ToggleResourceWrapper {
            value: Spoilers::Hidden,
        });
    } else {
        for e in content_spoilers_entity.iter() {
            if spoilers.value == Spoilers::Visible {
                commands.entity(e).trigger(|entity| ToggleButtonSwitcherEx {
                    entity,
                    trigger_state_as_event: false,
                    insert_state_as_resource: true,
                });
            }
        }
    }
}

pub fn setup_group_mode(
    mut commands: Commands,
    content_spoilers_entity: Query<Entity, With<ContentSpoilersMarker>>,
    spoilers: Res<ToggleResourceWrapper<Spoilers>>,
) {
    let mut vtt_data = VttData::default();
    vtt_data.mode = HexMapMode::RefereeViewing;
    vtt_data.session_type = Some(VttSessionType::Group);
    commands.insert_resource(vtt_data);
    commands.insert_resource(ToggleResourceWrapper {
        value: HexRevealPattern::Flower,
    });

    if content_spoilers_entity.is_empty() {
        commands.insert_resource(ToggleResourceWrapper {
            value: Spoilers::Visible,
        });
    } else {
        for e in content_spoilers_entity.iter() {
            if spoilers.value == Spoilers::Hidden {
                commands.entity(e).trigger(|entity| ToggleButtonSwitcherEx {
                    entity,
                    trigger_state_as_event: false,
                    insert_state_as_resource: true,
                });
            }
        }
    }
}
