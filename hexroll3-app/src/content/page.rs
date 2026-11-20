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

// Page rendering & page swap orchestration
//
// This module is mainly responsible for invoking content rendering and
// managing the its render targets.
// Specifically, it cares for the smooth dissolve between the current and
// any newly fetch content page.
//
// Note that the actual HTML parsing and rendering is done using the
// `demidom` module.
use std::{collections::HashMap, time::Duration};

use regex::Regex;

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::RenderLayers,
    ecs::system::SystemId,
    prelude::*,
    render::{
        render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
        view::Hdr,
    },
    window::{CursorGrabMode, CursorOptions, PrimaryWindow, SystemCursorIcon},
};
use bevy_simple_scroll_view::{ScrollTarget, ScrollView, ScrollableContent};
use bevy_tweening::lens::UiBackgroundColorLens;

use hexx::EdgeDirection;

use crate::{
    clients::{controller::RenderEntityContent, model::FetchEntityReason},
    hexmap::elements::{FetchEntityFromStorage, HexMapData},
    shared::{
        AppState,
        input::InputMode,
        layers::{RENDER_LAYER_CONTENT_OFFSCREEN, RENDER_LAYER_CONTENT_ONSCREEN},
        settings::Config,
        tweens::UiImageNodeAlphaLens,
        vtt::VttData,
        widgets::{
            buttons::{MenuButtonDisabled, SetButtonSwitcherEx, ToggleResourceWrapper},
            cursor::{CursorController, PointerOnHover},
        },
    },
    tokens::TokenTarget,
};

use super::{
    ContentDarkMode, ContentMode, EditableProxy, EntityRenderingCompleted, NpcAnchor,
    ScrollToAnchor,
    clipboard::CopyOnRightClick,
    context::{Bookmark, ContentContext, Spoilers},
    demidom::*,
    header::{
        EditableTitleInput, make_header_bundle, teardown_editable_title_post_edit,
        update_header_buttons_state,
    },
    viewport::get_split_content_metrics,
};

pub struct PageRendererPlugin;

impl Plugin for PageRendererPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            OnEnter(AppState::Live),
            (setup, setup_offscreen_node).chain(),
        );
        app.add_systems(
            Update,
            resize_offscreen_node.run_if(in_state(AppState::Live)),
        );
        app.add_systems(
            Update,
            update_header_buttons_state.run_if(in_state(ContentMode::SplitScreen)),
        );
        app.add_systems(
            Update,
            set_grip_size.run_if(in_state(ContentMode::SplitScreen)),
        );
        app.add_systems(
            Update,
            detect_esc_from_editable.run_if(in_state(ContentMode::SplitScreen)),
        );
        app.add_systems(
            Update,
            wasd_hex_navigation.run_if(in_state(ContentMode::SplitScreen)),
        );
        app.add_systems(
            Update,
            scroll_to_anchor_continous.run_if(in_state(ContentMode::SplitScreen)),
        );
        app.insert_resource(ContentContext::default());
        app.insert_state(ContentMode::MapOnly);
        app.add_observer(on_render_entity_content);
        app.add_observer(on_scroll_to_anchor);
    }
}

#[derive(Component)]
pub struct ContentCamera;

#[derive(Component)]
pub struct ContentPage;

#[derive(Component)]
pub struct ContentHeader;

#[derive(Component)]
struct ContentText;

#[derive(Component)]
struct ContentViewport;

#[derive(Resource)]
struct ContentAssets {
    main_font: Handle<Font>,
    main_font_bold: Handle<Font>,
    title_font: Handle<Font>,
    sigil_font: Handle<Font>,
    render_target: Handle<Image>,
    swap_system: SystemId,
}

#[derive(Component)]
struct ContentOffScreenNode;

#[derive(Component)]
struct ContentScroll;

#[derive(Component)]
struct PageCamera;

pub struct ContentPageModel {
    demidom: ContentDemidom,
}

#[derive(Component)]
pub struct Scrollbar;

#[derive(Component)]
pub struct ScrollbarGrip;

#[derive(Component)]
pub struct ScrollbarGripDragging;

#[derive(Component)]
pub struct ScrollbarPrimingNeeded;

impl ContentPageModel {
    pub fn from_entity_html(uid: &str, html: &str) -> Self {
        let data = html.replace("\n", "");
        let re = Regex::new(r#"> +<"#).unwrap();
        let data = re.replace_all(&data, "><").to_string();
        let parts: Vec<&str> = data.split("</h4>").collect();
        let (header_html, mut body_html) = (
            format!("{}</h4>", parts.get(0).unwrap()),
            parts[1..].join("</h4>"),
        );
        body_html.push_str("<p></p><p></p>");
        let mut header_demidom = DemidomElements::default();
        let mut body_demidom = DemidomElements::default();
        header_demidom.parse_entity_html(&header_html);
        body_demidom.parse_entity_html(&body_html);
        // TODO: Document this usecase
        ContentPageModel {
            demidom: ContentDemidom {
                uid: uid.to_string(),
                header: header_demidom.elements.take(),
                body: body_demidom.elements.take(),
            },
        }
    }
}

fn create_render_target(content_page_size: &Vec2) -> Image {
    let size = Extent3d {
        width: content_page_size.x as u32,
        height: content_page_size.y as u32,
        ..default()
    };

    let mut image = Image::new_fill(
        size,
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Bgra8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING
        | TextureUsages::COPY_DST
        | TextureUsages::RENDER_ATTACHMENT;

    image
}

fn resize_offscreen_node(
    windows: Query<&Window>,
    mut resize_events: MessageReader<bevy::window::WindowResized>,
    mut images: ResMut<Assets<Image>>,
    mut content_assets: ResMut<ContentAssets>,
    mut offscreen: Single<&mut Node, With<ContentOffScreenNode>>,
    mut page_cam: Single<&mut Camera, With<PageCamera>>,
    mut viewport: Single<&mut ImageNode, With<ContentViewport>>,
    ui_scale: Res<UiScale>,
) {
    for resize_event in resize_events.read() {
        if let Ok(window) = windows.get(resize_event.window) {
            let window_size = window.physical_size();
            if window_size.x < 128 || window_size.y < 128 {
                return;
            }
            let (_, _, _, content_page_size) = get_split_content_metrics(window_size);
            let handle = images.add(create_render_target(&content_page_size));
            content_assets.render_target = handle.clone();
            let inverse_ui_scale = 1.0 / ui_scale.max(0.25);
            offscreen.width = Val::Px(content_page_size.x as f32 * 0.8 * inverse_ui_scale);
            page_cam.target = handle.clone().into();
            viewport.image = handle.clone();
            // TODO: refresh content on resize?
        } else {
            warn!("Received a resize event without a window?")
        }
    }
}

fn setup_offscreen_node(
    window: Single<&Window, With<PrimaryWindow>>,
    mut images: ResMut<Assets<Image>>,
    mut content_assets: ResMut<ContentAssets>,
    mut offscreen: Single<&mut Node, With<ContentOffScreenNode>>,
    mut page_cam: Single<&mut Camera, With<PageCamera>>,
    mut viewport: Single<&mut ImageNode, With<ContentViewport>>,
    ui_scale: Res<UiScale>,
) {
    let window_size = window.physical_size();
    if window_size.x < 128 || window_size.y < 128 {
        return;
    }
    let (_, _, _, content_page_size) = get_split_content_metrics(window_size);
    let handle = images.add(create_render_target(&content_page_size));
    content_assets.render_target = handle.clone();
    let inverse_ui_scale = 1.0 / ui_scale.max(0.25);
    offscreen.width = Val::Px(content_page_size.x as f32 * 0.8 * inverse_ui_scale);
    page_cam.target = handle.clone().into();
    viewport.image = handle.clone();
}

struct GripMetrics {
    grip_height_in_px: f32,
    grip_movement_potential_in_px: f32,
    grip_pos_to_scrollable_ratio: f32,
}

fn compute_grip_metrics(
    scrollbar_height_in_px: f32,
    scrollable_area_height_in_px: f32,
    max_scroll: f32,
    ui_scale: f32,
) -> GripMetrics {
    let inverse_ui_scale = 1.0 / ui_scale.max(0.25);
    let ratio = (scrollbar_height_in_px / scrollable_area_height_in_px) * inverse_ui_scale;
    let grip_height_in_px = scrollbar_height_in_px * ratio;
    let grip_movement_potential_in_px =
        scrollbar_height_in_px * inverse_ui_scale - grip_height_in_px;
    let grip_pos_to_scrollable_ratio = max_scroll / grip_movement_potential_in_px;
    GripMetrics {
        grip_height_in_px,
        grip_movement_potential_in_px,
        grip_pos_to_scrollable_ratio,
    }
}

fn set_grip_size(
    page: Single<
        (
            Entity,
            &ScrollableContent,
            Option<&ScrollTarget>,
            &ComputedNode,
            Option<&ScrollbarPrimingNeeded>,
        ),
        (
            With<DemidomClipboardText>,
            Without<Scrollbar>,
            Without<ScrollbarGrip>,
        ),
    >,
    mut node: Single<
        &mut Node,
        (
            With<ScrollbarGrip>,
            Without<Scrollbar>,
            Without<ScrollbarGripDragging>,
        ),
    >,
    computed_node: Single<&mut ComputedNode, (Without<ScrollbarGrip>, With<Scrollbar>)>,
    mut commands: Commands,
    ui_scale: Res<UiScale>,
) {
    let (e, page_scrollable, maybe_scroll_target, computed_node_inner, maybe_priming) = &*page;
    let metrics = compute_grip_metrics(
        computed_node.size.y,
        computed_node_inner.size.y,
        page_scrollable.max_scroll,
        ui_scale.0,
    );

    node.height = Val::Px(metrics.grip_height_in_px);

    if let Some(scroll_target) = maybe_scroll_target {
        if !scroll_target.set_by_scrollbar {
            let node_pos_px =
                -page_scrollable.pos_y * (1.0 / metrics.grip_pos_to_scrollable_ratio);
            node.top = Val::Px(node_pos_px);
        }
    }
    if maybe_priming.is_some() {
        node.top = Val::Px(0.0);
        commands.entity(*e).try_remove::<ScrollbarPrimingNeeded>();
    }
}

fn setup(
    mut commands: Commands,
    spoilers: Res<ToggleResourceWrapper<Spoilers>>,
    asset_server: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
) {
    let handle = images.add(create_render_target(&Vec2::new(1024.0, 1024.0)));

    let swap_system = commands.register_system(swap_content_text_node);
    commands.insert_resource(ContentAssets {
        main_font: asset_server.load("fonts/crimsonpro.ttf"),
        main_font_bold: asset_server.load("fonts/crimsonpro-bold.ttf"),
        title_font: asset_server.load("fonts/oswald.ttf"),
        sigil_font: asset_server.load("fonts/sigils.ttf"),
        render_target: handle.clone(),
        swap_system,
    });

    let cam2 = commands
        .spawn((
            Name::new("PageCamera"),
            PageCamera,
            Camera3d::default(),
            Camera {
                clear_color: ClearColorConfig::Custom(Color::WHITE),
                target: handle.clone().into(),
                ..Default::default()
            },
            RenderLayers::from_layers(&[RENDER_LAYER_CONTENT_OFFSCREEN]),
        ))
        .id();

    let cam = commands
        .spawn((
            Name::new("ContentCamera"),
            ContentCamera,
            Camera3d::default(),
            Msaa::default(),
            bevy::core_pipeline::tonemapping::Tonemapping::None,
            Hdr,
            Camera {
                order: 1,
                viewport: Some(bevy::camera::Viewport::default()),
                clear_color: ClearColorConfig::None,
                ..Default::default()
            },
            RenderLayers::from_layers(&[RENDER_LAYER_CONTENT_ONSCREEN]),
        ))
        .id();
    commands
        .spawn((
            ContentOffScreenNode,
            Name::new("ContentOffScreen"),
            Node {
                position_type: PositionType::Relative,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                align_self: AlignSelf::Stretch,
                justify_self: JustifySelf::Stretch,
                flex_wrap: FlexWrap::Wrap,
                justify_content: JustifyContent::FlexStart,
                align_items: AlignItems::FlexStart,
                align_content: AlignContent::FlexStart,
                overflow: Overflow::scroll_y(), // n.b.
                ..default()
            },
            RenderLayers::layer(RENDER_LAYER_CONTENT_OFFSCREEN),
            UiTargetCamera(cam2),
        ))
        .with_child(make_text_node_bundle());
    commands
        .spawn((
            Name::new("ContentPanel"),
            ContentPage,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            RenderLayers::layer(RENDER_LAYER_CONTENT_OFFSCREEN),
            UiTargetCamera(cam),
            BackgroundColor(Color::WHITE),
        ))
        .with_children(|mut c| {
            make_header_bundle(&mut c, &asset_server, &spoilers.value);
            c.spawn((
                ContentScroll,
                ScrollView {
                    scroll_speed: 9000.0,
                },
                Name::new("ContentPage"),
                Node {
                    position_type: PositionType::Relative,
                    left: Val::Px(0.0),
                    top: Val::Px(100.0),
                    width: Val::Percent(100.0),
                    padding: UiRect {
                        left: Val::Percent(10.),
                        right: Val::Percent(10.),
                        top: Val::Percent(5.),
                        bottom: Val::Percent(15.),
                    },
                    align_self: AlignSelf::Stretch,
                    justify_self: JustifySelf::Stretch,
                    flex_wrap: FlexWrap::Wrap,
                    justify_content: JustifyContent::FlexStart,
                    align_items: AlignItems::FlexStart,
                    align_content: AlignContent::FlexStart,
                    overflow: Overflow::scroll_y(), // n.b.
                    ..default()
                },
                RenderLayers::layer(RENDER_LAYER_CONTENT_ONSCREEN),
                UiTargetCamera(cam),
                Pickable {
                    should_block_lower: false,
                    is_hoverable: true,
                },
            ))
            .with_child(make_viewport_bundle(handle.clone()));

            c.spawn((
                Scrollbar,
                Name::new("scrollbar"),
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(100.0),
                    right: Val::Px(0.0),
                    width: Val::Px(10.0),
                    bottom: Val::Px(0.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
                Pickable {
                    should_block_lower: true,
                    is_hoverable: true,
                },
            ))
            .with_children(|c| {
                c.spawn((
                    ScrollbarGrip,
                    Name::new("scrollbar_grip"),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(0.0),
                        left: Val::Px(0.0),
                        width: Val::Px(10.0),
                        height: Val::Px(44.0),
                        ..default()
                    },
                    BackgroundColor(Color::BLACK),
                    Pickable {
                        should_block_lower: true,
                        is_hoverable: true,
                    },
                ))
                .custom_pointer_on_hover(SystemCursorIcon::Grab)
                .observe(
                    move |trigger: On<Pointer<DragStart>>,
                          mut commands: Commands,
                          window: Single<Entity, With<PrimaryWindow>>| {
                        commands.entity(*window).insert(CursorOptions {
                            visible: false,
                            grab_mode: CursorGrabMode::None,
                            hit_test: true,
                        });
                        commands
                            .entity(trigger.entity)
                            .try_insert(ScrollbarGripDragging);
                    },
                )
                .observe(
                    move |trigger: On<Pointer<DragEnd>>,
                          mut commands: Commands,
                          window: Single<Entity, With<PrimaryWindow>>| {
                        commands.entity(*window).insert(CursorOptions {
                            visible: true,
                            grab_mode: CursorGrabMode::None,
                            hit_test: true,
                        });
                        commands
                            .entity(trigger.entity)
                            .try_remove::<ScrollbarGripDragging>();
                    },
                )
                .observe(
                    move |trigger: On<Pointer<Drag>>,
                          mut commands: Commands,
                          ui_scale: Res<UiScale>,
                          mut nodes: Query<(&mut Node, &ChildOf)>,
                          computed_nodes: Query<&ComputedNode>,
                          mainpage: Single<Entity, With<ContentScroll>>,
                          page: Single<
                        (Entity, &ScrollableContent, &ComputedNode),
                        With<DemidomClipboardText>,
                    >| {
                        let (page_entity, page_scrollable, computed_node_inner) = &*page;
                        let y_offset = trigger.delta.y;
                        let Ok((mut node, child_of)) = nodes.get_mut(trigger.entity) else {
                            return;
                        };
                        let Ok(computed_node) = computed_nodes.get(child_of.0) else {
                            return;
                        };
                        let Val::Px(curr) = node.top else {
                            return;
                        };
                        commands.entity(*mainpage).insert(Interaction::None);

                        let metrics = compute_grip_metrics(
                            computed_node.size.y,
                            computed_node_inner.size.y,
                            page_scrollable.max_scroll,
                            ui_scale.0,
                        );

                        let node_pos_px = (curr + y_offset)
                            .max(0.0)
                            .min(metrics.grip_movement_potential_in_px);

                        node.top = Val::Px(node_pos_px);
                        let mut target = ScrollTarget::from_value(
                            -node_pos_px * metrics.grip_pos_to_scrollable_ratio,
                            page_scrollable.max_scroll,
                            true,
                        );
                        target.set_by_scrollbar = true;
                        commands.entity(*page_entity).insert(target);
                    },
                );
            });
        });
}

fn swap_content_text_node(
    mut commands: Commands,
    offscreen_host: Single<Entity, With<ContentOffScreenNode>>,
    mut content_entity: Single<(Entity, &mut ComputedNode), With<ContentText>>,
    viewport_host: Single<Entity, With<ContentScroll>>,
    content_assets: Res<ContentAssets>,
    ui_scale: Res<UiScale>,
) {
    // Clear any existing viewport content
    commands
        .entity(*viewport_host)
        .despawn_related::<Children>();
    // Move the content rendered offscreen to the viewport
    commands
        .entity(content_entity.0)
        .remove::<ChildOf>()
        .insert(ChildOf(*viewport_host))
        .insert(ScrollbarPrimingNeeded)
        .remove::<ContentText>();

    // NOTE: we have to do this silly thing to make bevy_simple_scroll_view plugin
    // happy - as it will only set max_y after ComputedNode will change.

    let inverse_ui_scale = 1.0 / ui_scale.max(0.25);
    content_entity.1.inverse_scale_factor = inverse_ui_scale;

    // Create a new offscreen bundle
    commands
        .spawn(make_text_node_bundle())
        .insert(ChildOf(*offscreen_host));
    commands
        .spawn(make_viewport_bundle(content_assets.render_target.clone()))
        .insert(ChildOf(*viewport_host));
}

fn make_text_node_bundle() -> impl Bundle {
    (
        ScrollableContent::default(),
        Node {
            position_type: PositionType::Relative,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            align_self: AlignSelf::Stretch,
            justify_self: JustifySelf::Stretch,
            flex_wrap: FlexWrap::Wrap,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::FlexStart,
            align_content: AlignContent::FlexStart,
            ..default()
        },
        Pickable {
            should_block_lower: true,
            is_hoverable: true,
        },
        ContentText,
    )
}

fn make_viewport_bundle(image: Handle<Image>) -> impl Bundle {
    (
        ContentViewport,
        ImageNode {
            image,
            color: Color::WHITE.with_alpha(0.0),
            ..default()
        },
        Pickable {
            should_block_lower: false,
            ..default()
        },
        Node {
            position_type: PositionType::Absolute,
            align_self: AlignSelf::Stretch,
            justify_self: JustifySelf::Stretch,
            width: Val::Percent(100.0),
            ..default()
        },
    )
}

pub struct ContentDemidom {
    pub uid: String,
    pub header: HashMap<usize, Element>,
    pub body: HashMap<usize, Element>,
}

fn render_entity_page(
    page_model: &ContentPageModel,
    mut header: Single<(Entity, &mut Node), With<ContentHeader>>,
    page: Single<Entity, With<ContentText>>,
    off: Single<(Entity, &BackgroundColor), With<ContentPage>>,
    viewport: Single<(Entity, &ComputedNode), With<ContentViewport>>,
    mut page_camera: Single<&mut Camera, With<PageCamera>>,
    content_assets: &ContentAssets,
    content_stuff: &ContentContext,
    content_dark_mode: &ContentDarkMode,
    asset_server: &AssetServer,
    app_config: &Config,
    mut commands: &mut Commands,
) -> Option<DemidomResponse> {
    let data = &page_model.demidom;
    commands.entity(*page).despawn_related::<Children>();
    commands.entity(header.0).despawn_related::<Children>();
    // NOTE: ensure we apply the correct day/night theme in case
    // this has changed and we are refreshing the content page
    let page_theme = app_config.daytime_page_theme(&*content_dark_mode);
    {
        commands.entity(off.0).insert(bevy_tweening::Animator::new(
            bevy_tweening::Tween::new(
                EaseFunction::QuadraticIn,
                Duration::from_millis(200),
                UiBackgroundColorLens {
                    start: off.1.0,
                    end: page_theme.bg,
                },
            ),
        ));
        page_camera.clear_color = ClearColorConfig::Custom(page_theme.bg);
    }
    commands
        .entity(viewport.0)
        .try_insert(bevy_tweening::Animator::new(
            bevy_tweening::Tween::new(
                EaseFunction::QuadraticIn,
                Duration::from_millis(400),
                UiImageNodeAlphaLens { from: 0.0, to: 1.0 },
            )
            .with_completed_system(content_assets.swap_system),
        ));
    let theme_icons = DemidomIcons {
        toc_icon: asset_server.load("icons/icon-pin.ktx2"),
        map_icon: asset_server.load("icons/icon-region.ktx2"),
        dice_icon: asset_server.load("icons/icon-dice.ktx2"),
        chevron_icon: asset_server.load("icons/icon-chevron-128.ktx2"),
        skull_icon: asset_server.load("icons/icon-skull-256.ktx2"),
    };
    let mut body_context = DemidomRenderContext {
        parent: *page,
        theme: DemidomTheme {
            regular_text_font: content_assets.main_font.clone(),
            bold_text_font: content_assets.main_font_bold.clone(),
            regular_title_font: content_assets.title_font.clone(),
            sigils_font: content_assets.sigil_font.clone(),
            icons: theme_icons.clone(),
            text_color: page_theme.text,
            link_background: page_theme.link_bg,
            ruler_color: page_theme.link_bg,
            table_row_odd: page_theme.table_row_odd,
            table_row_even: page_theme.table_row_even,
            table_header: page_theme.table_header,
        },
        table: None,
        space_if_needed: 0,
        text_node_params: crate::content::demidom::TextNodeParams::default(),
        unlocked: content_stuff.unlocked,
        spoilers: content_stuff.spoilers,
        attachments: None,
    };
    let fs = (18.0 + (((viewport.1.size().x - 500.0).min(500.0) / 500.0) * 6.0))
        .min(24.0)
        .max(18.0);
    header.1.row_gap = Val::Px(((fs - 18.0) / 6.0) * -8.0);
    let font = DemidomContextFont {
        face: body_context.theme.regular_text_font.clone(),
        // TODO: Make the font size or range configurable (was originally 21.0)
        size: fs,
        background: None,
    };
    let possible_body_rendering_response = render_demidom(
        &mut commands,
        data.body.clone(),
        &mut body_context,
        font.clone(),
        1,
    );
    if let Some(body_rendering_response) = possible_body_rendering_response {
        commands
            .entity(*page)
            .insert(DemidomClipboardText {
                text: body_rendering_response.text.clone(),
            })
            .copy_on_right_click(&body_context);
    } else {
        warn!("That's odd, body rendering did not have a response value.",)
    }

    let mut header_context = DemidomRenderContext {
        parent: header.0,
        theme: DemidomTheme {
            regular_text_font: content_assets.main_font.clone(),
            bold_text_font: content_assets.main_font_bold.clone(),
            regular_title_font: content_assets.title_font.clone(),
            sigils_font: content_assets.sigil_font.clone(),
            text_color: Color::WHITE,
            link_background: Color::srgb_u8(5, 5, 5),
            icons: theme_icons.clone(),
            ruler_color: Color::srgb_u8(230, 230, 230),
            table_row_odd: page_theme.table_row_odd,
            table_row_even: page_theme.table_row_even,
            table_header: page_theme.table_header,
        },
        table: None,
        space_if_needed: 0,
        text_node_params: crate::content::demidom::TextNodeParams::default(),
        unlocked: content_stuff.unlocked,
        spoilers: content_stuff.spoilers,
        attachments: None,
    };
    let header_rendering_response = render_demidom(
        &mut commands,
        data.header.clone(),
        &mut header_context,
        font,
        1,
    );
    header_rendering_response
}

fn scroll_to_anchor_continous(
    cmd: Single<(Entity, &ScrollToAnchorCommand)>,
    mut commands: Commands,
    page: Single<(Entity, &ScrollableContent, &ChildOf), With<DemidomClipboardText>>,
    anchors: Query<(&NpcAnchor, &UiGlobalTransform)>,
    global_transforms: Query<&UiGlobalTransform>,
    computed_nodes: Query<&ComputedNode>,
    ui_scale: Res<UiScale>,
) {
    let inverse_ui_scale = 1.0 / ui_scale.max(0.25);
    let (page_entity, page_scrollable, page_child_of) = &*page;

    let (Ok(parent_global_transform), Ok(parent_computed_node)) = (
        global_transforms.get(page_child_of.0),
        computed_nodes.get(page_child_of.0),
    ) else {
        return;
    };

    let gap =
        ((parent_global_transform.translation.y * 2.0) - parent_computed_node.size.y) / 2.0;

    let anchor_entity = anchors.iter().find(|v| v.0.0 == cmd.1.0);
    if let Some((_, tx)) = anchor_entity {
        if tx.translation.y > 0.0 && page_scrollable.max_scroll > 0.0 {
            commands
                .entity(*page_entity)
                .insert(ScrollTarget::from_value(
                    (page_scrollable.pos_y - tx.translation.y + gap) * inverse_ui_scale,
                    page_scrollable.max_scroll,
                    false,
                ));
            commands.entity(cmd.0).try_despawn();
        }
    }
}

#[derive(Component)]
struct ScrollToAnchorCommand(String);

fn on_scroll_to_anchor(
    trigger: On<ScrollToAnchor>,
    mut commands: Commands,
    existing_commands: Query<Entity, With<ScrollToAnchorCommand>>,
) {
    existing_commands
        .iter()
        .for_each(|e| commands.entity(e).try_despawn());
    commands.spawn(ScrollToAnchorCommand(trigger.anchor.clone()));
}

fn on_render_entity_content(
    trigger: On<RenderEntityContent>,
    mut commands: Commands,
    content_assets: Option<Res<ContentAssets>>,
    header: Single<(Entity, &mut Node), With<ContentHeader>>,
    page: Single<Entity, With<ContentText>>,
    off: Single<(Entity, &BackgroundColor), With<ContentPage>>,
    viewport: Single<(Entity, &ComputedNode), With<ContentViewport>>,
    page_camera: Single<&mut Camera, With<PageCamera>>,
    asset_server: Res<AssetServer>,
    mut next_content_mode: ResMut<NextState<ContentMode>>,
    mut content_stuff: ResMut<ContentContext>,
    content_dark_mode: Res<ContentDarkMode>,
    app_config: Res<Config>,
    window: Single<Entity, With<PrimaryWindow>>,
    reroller: Single<Entity, With<super::header::RerollButtonMarker>>,
    mut cursor_controller: ResMut<CursorController>,
    spoilers: Res<ToggleResourceWrapper<Spoilers>>,
) {
    let Some(content_assets) = content_assets else {
        return;
    };
    let data = &trigger.data;
    let why = &trigger.why;
    content_stuff.spoilers = spoilers.value == Spoilers::Hidden;

    let resp = render_entity_page(
        data,
        header,
        page,
        off,
        viewport,
        page_camera,
        content_assets.as_ref(),
        content_stuff.as_ref(),
        content_dark_mode.as_ref(),
        asset_server.as_ref(),
        app_config.as_ref(),
        &mut commands,
    );

    next_content_mode.set(ContentMode::SplitScreen);

    cursor_controller.done(&mut commands, *window);

    // NOTE: If this is just a content refresh, no need to continue.
    if *why == FetchEntityReason::Refresh {
        if let Some(anchor) = &trigger.anchor {
            commands.trigger(ScrollToAnchor {
                anchor: anchor.clone(),
            });
        }
        return;
    }

    content_stuff.set_current_uid(trigger.uid.to_string(), why);
    if *why != FetchEntityReason::History {
        content_stuff.invalidate_forward_navigation();
    }

    if let Some(resp) = resp {
        commands.run_system_cached(set_header_state);
        if !resp.rerollable {
            if content_stuff.unlocked {
                commands.entity(*reroller).try_insert(MenuButtonDisabled);
            }
            content_stuff.rerollable = false;
        } else {
            if content_stuff.unlocked {
                commands
                    .entity(*reroller)
                    .try_remove::<MenuButtonDisabled>();
            }
            content_stuff.rerollable = true;
        }
        commands.trigger(EntityRenderingCompleted {
            uid: data.demidom.uid.clone(),
            anchor: trigger.anchor.clone(),
            map_coords: resp.coords,
            fetch_reason: why.clone(),
        })
    }
}

fn set_header_state(
    mut commands: Commands,
    content_context: Res<ContentContext>,
    bookmark: Single<
        Entity,
        (
            With<super::header::ContentBookmarkMarker>,
            Without<super::header::RerollButtonMarker>,
        ),
    >,
    vtt_data: Res<VttData>,
) {
    if let Some(uid) = &content_context.current_entity_uid {
        if vtt_data.is_bookmarked(uid) {
            commands
                .entity(*bookmark)
                .trigger(|entity| SetButtonSwitcherEx {
                    entity,
                    state: Bookmark::On,
                });
        } else {
            commands
                .entity(*bookmark)
                .trigger(|entity| SetButtonSwitcherEx {
                    entity,
                    state: Bookmark::Off,
                });
        }
    }
}

fn detect_esc_from_editable(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut next_content_mode: ResMut<NextState<ContentMode>>,
    any_editables: Query<Entity, (With<EditableTitleInput>, Without<EditableProxy>)>,
    proxies: Query<Entity, With<EditableProxy>>,
    mut commands: Commands,
) {
    if keyboard.just_pressed(KeyCode::Escape) {
        if any_editables.is_empty() {
            next_content_mode.set(ContentMode::MapOnly);
        } else {
            for p in proxies.iter() {
                commands
                    .entity(p)
                    .insert(Visibility::Inherited)
                    .remove::<EditableProxy>();
            }
            any_editables
                .iter()
                .for_each(|e| commands.entity(e).try_despawn());
            commands.run_system_cached_with(teardown_editable_title_post_edit, false);
        }
    }
}

fn wasd_hex_navigation(
    keyboard: Res<ButtonInput<KeyCode>>,
    content_context: Res<ContentContext>,
    map_data: Res<HexMapData>,
    mut commands: Commands,
    input_mode: Res<InputMode>,
) {
    if !input_mode.keyboard_available() {
        return;
    }
    let direction = if keyboard.just_pressed(KeyCode::KeyW) {
        EdgeDirection::FLAT_SOUTH
    } else if keyboard.just_pressed(KeyCode::KeyS) {
        EdgeDirection::FLAT_NORTH
    } else if keyboard.just_pressed(KeyCode::KeyA) {
        EdgeDirection::FLAT_NORTH_WEST
    } else if keyboard.just_pressed(KeyCode::KeyD) {
        EdgeDirection::FLAT_NORTH_EAST
    } else if keyboard.just_pressed(KeyCode::KeyQ) {
        EdgeDirection::FLAT_SOUTH_WEST
    } else if keyboard.just_pressed(KeyCode::KeyE) {
        EdgeDirection::FLAT_SOUTH_EAST
    } else {
        return;
    };
    let Some(current_uid) = &content_context.current_hex_uid else {
        return;
    };
    let Some(&current_hex) = map_data.coords.get(current_uid) else {
        return;
    };
    let neighbor_hex = current_hex.neighbor(direction);
    let Some(neighbor_tile) = map_data.hexes.get(&neighbor_hex) else {
        return;
    };
    commands.trigger(FetchEntityFromStorage {
        uid: neighbor_tile.uid.clone(),
        anchor: None,
        why: FetchEntityReason::SystemNavigation,
    });
}

pub fn solo_follow_navigation(
    area_uid: String,
) -> impl Fn(
    On<Pointer<Move>>,
    Query<&TokenTarget>,
    Commands,
    Res<State<ContentMode>>,
    Res<ContentContext>,
    Res<VttData>,
) {
    move |_, token_target, mut commands, content_mode, content_context, vtt_data| {
        if vtt_data.is_solo() {
            if !token_target.is_empty() {
                if *content_mode == ContentMode::SplitScreen {
                    if let Some(content_uid) = &content_context.current_entity_uid
                        && content_uid != &area_uid
                    {
                        commands.trigger(FetchEntityFromStorage {
                            uid: area_uid.to_string(),
                            anchor: None,
                            why: FetchEntityReason::TokenMovement,
                        });
                    }
                }
            }
        }
    }
}
