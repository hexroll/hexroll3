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

// App-wide Virtual Tabletop Data
use std::fmt;

use serde::{
    Deserialize, Serialize,
    de::{Deserializer, Visitor},
    ser::{SerializeMap, Serializer},
};

use crate::hexmap::HexMapJson;

use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;

use hexx::Hex;

#[derive(Event)]
pub struct StoreVttState;

#[derive(Event, Clone)]
pub struct LoadVttState;

#[derive(Debug, Default, Serialize, Deserialize, Clone, PartialEq)]
pub enum VttSessionType {
    #[default]
    Group,
    Solo,
}

#[derive(Debug, Resource, Default, Serialize, Deserialize, Clone)]
pub struct SandboxBookmark {
    pub uid: Option<String>,
    pub pos: Option<Vec2>,
    pub zoom: Option<f32>,
    pub extent: Option<Vec2>,
}

#[derive(Debug, Resource, Default, Serialize, Deserialize, Clone)]
// When adding ephemeral data, ensure to set it
// in patch_ephemeral_state below
pub struct VttData {
    pub node_name: String,
    pub mode: HexMapMode,
    #[serde(
        serialize_with = "serialize_revealed_state",
        deserialize_with = "deserialize_revealed_state"
    )]
    pub revealed: HashMap<Hex, HexRevealState>,
    pub revealed_ocean: HashSet<Hex>,
    pub open_doors: HashSet<String>,
    pub session_type: Option<VttSessionType>,
    pub bookmarks: Option<Vec<SandboxBookmark>>,
    #[serde(skip)]
    pub invalidate_map: bool,
    #[serde(skip)]
    pub edit_mode: bool,
    #[serde(skip)]
    pub cache: Option<HexMapJson>,
    #[serde(skip)]
    pub buffer: String,
}

impl VttData {
    pub fn patch_ephemeral_state(&mut self, existing_data: &VttData) {
        self.mode = if let Some(session_type) = &self.session_type {
            if *session_type == VttSessionType::Solo {
                HexMapMode::RefereeAsPlayer
            } else {
                HexMapMode::RefereeViewing
            }
        } else {
            existing_data.mode.clone()
        };
        // NOTE: This is needed for the initial solo-mode setup.
        if self.session_type.is_none() {
            self.session_type = existing_data.session_type.clone();
        }
        self.node_name = existing_data.node_name.clone();
        self.cache = existing_data.cache.clone();
        self.edit_mode = existing_data.edit_mode;
    }
    pub fn is_solo(&self) -> bool {
        let Some(session_type) = &self.session_type else {
            return false;
        };
        *session_type == VttSessionType::Solo
    }

    pub fn is_remote_player(&self) -> bool {
        self.mode.is_player() && !self.is_solo()
    }

    pub fn is_joined_player(&self) -> bool {
        self.mode == HexMapMode::Player
    }

    pub fn is_player(&self) -> bool {
        self.mode.is_player()
    }

    pub fn revealed_hex_layer(&self, hex: &Hex) -> i32 {
        if let Some(state) = self.revealed.get(hex) {
            return match state {
                HexRevealState::Unrevealed(Some(layer)) => *layer as i32,
                HexRevealState::Unrevealed(None) => -1,
                HexRevealState::Partial(Some(layer)) => *layer as i32,
                HexRevealState::Partial(None) => -1,
                HexRevealState::Full(Some(layer)) => *layer as i32,
                HexRevealState::Full(None) => 0,
            };
        } else {
            return 0;
        }
    }

    pub fn prune_duplicate_oceans(&mut self) {
        self.revealed_ocean
            .retain(|v| !self.revealed.contains_key(v));
    }

    pub fn ocean_upgrade(&mut self, hex_coords: &Hex) -> bool {
        if self.revealed_ocean.contains(hex_coords) {
            self.revealed
                .insert(*hex_coords, HexRevealState::Full(Some(0)));
            self.revealed_ocean.remove(hex_coords);
            true
        } else {
            false
        }
    }

    pub fn toggle_bookmark(&mut self, uid: String) {
        let bookmarks = self.bookmarks.get_or_insert_with(Vec::new);
        if let Some(pos) = bookmarks
            .iter()
            .position(|b| b.uid.as_deref() == Some(&uid))
        {
            bookmarks.remove(pos);
        } else {
            bookmarks.insert(
                0,
                SandboxBookmark {
                    uid: Some(uid),
                    pos: None,
                    zoom: None,
                    extent: None,
                },
            );
        }
    }

    pub fn is_bookmarked(&self, uid: &str) -> bool {
        self.bookmarks
            .as_ref()
            .is_some_and(|v| v.iter().any(|b| b.uid.as_deref() == Some(uid)))
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize, Clone, Copy)]
pub enum HexRevealState {
    #[serde(rename = "UR")]
    Unrevealed(Option<u32>),
    #[serde(rename = "PT")]
    Partial(Option<u32>),
    #[serde(rename = "FL")]
    Full(Option<u32>),
}
impl HexRevealState {
    pub fn is_partially_revealed(&self) -> bool {
        match self {
            HexRevealState::Partial(_) => true,
            _ => false,
        }
    }
    pub fn player_state(&self) -> Option<Self> {
        match self {
            HexRevealState::Unrevealed(_) => None,
            HexRevealState::Partial(_) => Some(HexRevealState::Partial(None)),
            HexRevealState::Full(_) => Some(*self),
        }
    }
    pub fn reset_layer(&mut self) {
        *self = match self {
            HexRevealState::Unrevealed(_) => HexRevealState::Unrevealed(Some(0)),
            HexRevealState::Partial(_) => HexRevealState::Partial(Some(0)),
            HexRevealState::Full(_) => HexRevealState::Full(Some(0)),
        }
    }
}

#[derive(Debug, PartialEq, Default, Serialize, Deserialize, Clone)]
pub enum HexMapMode {
    #[default]
    #[serde(rename = "V")]
    RefereeViewing,
    #[serde(rename = "R")]
    RefereeRevealing,
    #[serde(rename = "P")]
    Player,
    #[serde(rename = "A")]
    RefereeAsPlayer,
}

impl HexMapMode {
    pub fn is_player(&self) -> bool {
        *self == HexMapMode::Player || *self == HexMapMode::RefereeAsPlayer
    }
    pub fn is_referee(&self) -> bool {
        match self {
            HexMapMode::RefereeViewing
            | HexMapMode::RefereeRevealing
            | HexMapMode::RefereeAsPlayer => true,
            _ => false,
        }
    }
    pub fn mask_visibility(&self, revealed: bool) -> Visibility {
        match self {
            HexMapMode::RefereeRevealing => {
                if revealed {
                    Visibility::Hidden
                } else {
                    Visibility::Visible
                }
            }
            _ => Visibility::Hidden,
        }
    }
}

#[derive(Event, Component, Default, PartialEq, Clone)]
pub enum PlayerPreview {
    #[default]
    Off,
    On,
}

fn serialize_revealed_state<S>(
    map: &HashMap<Hex, HexRevealState>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let mut seq = serializer.serialize_map(Some(map.len()))?;
    for (key, value) in map {
        seq.serialize_entry(&format!("{},{}", key.x, key.y), value)?;
    }
    seq.end()
}

fn deserialize_revealed_state<'de, D>(
    deserializer: D,
) -> Result<HashMap<Hex, HexRevealState>, D::Error>
where
    D: Deserializer<'de>,
{
    struct HexMapVisitor;

    impl<'de> Visitor<'de> for HexMapVisitor {
        type Value = HashMap<Hex, HexRevealState>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a map of string keys to HexRevealState")
        }

        fn visit_map<V>(self, mut map: V) -> Result<Self::Value, V::Error>
        where
            V: serde::de::MapAccess<'de>,
        {
            let mut result = HashMap::new();
            while let Some((key, value)) = map.next_entry::<String, HexRevealState>()? {
                let (x, y) = key.split_once(',').unwrap();
                let hex = Hex {
                    x: x.parse().map_err(serde::de::Error::custom)?,
                    y: y.parse().map_err(serde::de::Error::custom)?,
                };
                result.insert(hex, value);
            }
            Ok(result)
        }
    }
    deserializer.deserialize_map(HexMapVisitor)
}
