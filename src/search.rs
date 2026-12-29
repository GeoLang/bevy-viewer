use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::tasks::{IoTaskPool, Task, block_on, poll_once};
use bevy_3d_tiles::geodesy::geodetic_to_ecef;
use bevy_3d_tiles::{EcefOrigin, Tiles3dSet};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use bevy_panorbit_camera::PanOrbitCamera;
use serde::Deserialize;

use crate::elements::{Action, Element, Selected, elements_url, read_json};
use crate::placement::Sphere;
use crate::visibility::ElementVisibility;
use crate::{Scene, view_of};

const PANEL_WIDTH: f32 = 260.0;
const SMALLEST_VIEW_RADIUS: f64 = 3.0;

#[derive(Resource, Default)]
pub enum Search {
    #[default]
    Nothing,
    Loading(Task<Result<Found, String>>),
    Ready(Found),
    Failed(String),
}

#[derive(Default)]
pub struct Found {
    total: usize,
    hits: Vec<Hit>,
}

struct Hit {
    element: Element,
    class: String,
    name: Option<String>,
    location: Option<Location>,
}

#[derive(Deserialize)]
struct SearchPage {
    total: usize,
    items: Vec<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    id: String,
    location: Option<Location>,
    properties: SearchItemProperties,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchItemProperties {
    class_name: String,
    user_label: Option<String>,
}

#[derive(Clone, Deserialize)]
struct Location {
    center: GeographicPoint,
    radius: f64,
}

#[derive(Clone, Deserialize)]
struct GeographicPoint {
    longitude: f64,
    latitude: f64,
    height: f64,
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Search>()
        .add_systems(
            Update,
            (start_search, receive_hits, pick_hit)
                .chain()
                .before(Tiles3dSet::Receive),
        )
        .add_systems(EguiPrimaryContextPass, show_panel);
}

fn start_search(mut actions: MessageReader<Action>, scene: Res<Scene>, mut search: ResMut<Search>) {
    for action in actions.read() {
        let Action::Search(text) = action else {
            continue;
        };
        let (urls, text) = (scene.urls.clone(), text.clone());
        *search =
            Search::Loading(IoTaskPool::get().spawn(async move { search_models(&urls, &text) }));
    }
}

fn search_models(tileset_urls: &[String], text: &str) -> Result<Found, String> {
    let mut found = Found::default();
    for (model, tileset_url) in tileset_urls.iter().enumerate() {
        let mut url = elements_url(tileset_url, "search")?;
        url.query_pairs_mut().append_pair("search", text);
        let page: SearchPage = read_json(&url)?;
        found.total += page.total;
        found.hits.extend(page.items.into_iter().map(|item| Hit {
            element: Element { model, id: item.id },
            class: item.properties.class_name,
            name: item.properties.user_label,
            location: item.location,
        }));
    }
    Ok(found)
}

fn receive_hits(mut search: ResMut<Search>) {
    let Search::Loading(task) = search.bypass_change_detection() else {
        return;
    };
    if let Some(answer) = block_on(poll_once(task)) {
        *search = match answer {
            Ok(found) => Search::Ready(found),
            Err(error) => Search::Failed(error),
        };
    }
}

fn pick_hit(
    mut actions: MessageReader<Action>,
    search: Res<Search>,
    origin: Res<EcefOrigin>,
    mut selected: ResMut<Selected>,
    mut visibility: ResMut<ElementVisibility>,
    camera: Single<(&mut Transform, Option<&mut PanOrbitCamera>), With<Camera3d>>,
) {
    let picked = actions.read().filter_map(|action| match action {
        Action::Pick(index) => Some(*index),
        _ => None,
    });
    let (Some(index), Search::Ready(found)) = (picked.last(), &*search) else {
        return;
    };
    let Some(hit) = found.hits.get(index) else {
        return;
    };
    visibility.show(&hit.element.owner());
    selected.0 = Some(hit.element.clone());
    let (Some(location), Some(world)) = (&hit.location, origin.world_from_ecef) else {
        return;
    };
    let GeographicPoint {
        longitude,
        latitude,
        height,
    } = location.center;
    let sphere = Sphere {
        center: world.transform_point3(DVec3::from(geodetic_to_ecef(latitude, longitude, height))),
        radius: location.radius.max(SMALLEST_VIEW_RADIUS),
    };
    let view = view_of(&sphere);
    let (mut transform, orbit) = camera.into_inner();
    match orbit {
        Some(mut orbit) => {
            orbit.target_focus = sphere.center.as_vec3();
            orbit.target_radius = view.translation.distance(orbit.target_focus);
        }
        None => *transform = view,
    }
}

fn show_panel(
    mut contexts: EguiContexts,
    search: Res<Search>,
    visibility: Res<ElementVisibility>,
    mut text: Local<String>,
    mut actions: MessageWriter<Action>,
) -> Result {
    egui::Window::new("Search")
        .anchor(egui::Align2::LEFT_TOP, [12.0, 12.0])
        .max_width(PANEL_WIDTH)
        .show(contexts.ctx_mut()?, |ui| {
            let field =
                ui.add(egui::TextEdit::singleline(&mut *text).hint_text("Name or GlobalId"));
            let is_entered =
                field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if is_entered && !text.trim().is_empty() {
                actions.write(Action::Search(text.trim().to_string()));
            }
            match &*search {
                Search::Nothing => {}
                Search::Loading(_) => {
                    ui.label("Loading");
                }
                Search::Failed(error) => {
                    ui.label(error);
                }
                Search::Ready(found) => {
                    ui.label(format!("{} of {} elements", found.hits.len(), found.total));
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .show(ui, |ui| {
                            for (index, hit) in found.hits.iter().enumerate() {
                                let label = hit.name.as_deref().unwrap_or(&hit.element.id);
                                if ui.link(label).on_hover_text(&hit.class).clicked() {
                                    actions.write(Action::Pick(index));
                                }
                            }
                        });
                }
            }
            if !visibility.everything_is_shown() && ui.button("Show all elements").clicked() {
                actions.write(Action::ShowAll);
            }
        });
    Ok(())
}

pub fn print_hits(search: &Search) {
    match search {
        Search::Nothing | Search::Loading(_) => println!("no search"),
        Search::Failed(error) => println!("search failed: {error}"),
        Search::Ready(found) => {
            println!("found {}", found.total);
            for hit in &found.hits {
                let name = hit.name.as_deref().unwrap_or_default();
                println!("hit {}\t{}\t{name}", hit.element.owner(), hit.class);
            }
        }
    }
}
