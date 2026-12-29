use std::collections::BTreeMap;

use bevy::asset::RenderAssetUsages;
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;
use bevy::tasks::{IoTaskPool, Task, block_on, poll_once};
use bevy_3d_tiles::{TileFeaturePick, TileFeatureResolver, TilePickMesh, Tiles3dSet};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};
use reqwest::Url;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::Scene;
use crate::placement::{fetch, without_query};

const HIGHLIGHT: Color = Color::srgb(1.0, 0.55, 0.0);
const PANEL_WIDTH: f32 = 340.0;

#[derive(Message, Clone, Debug, PartialEq)]
pub enum Action {
    Click(Vec2),
    Hide,
    Isolate,
    ShowAll,
    Search(String),
    Pick(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub model: usize,
    pub id: String,
}

impl Element {
    pub fn owner(&self) -> String {
        format!("{}/{}", self.model, self.id)
    }

    pub fn from_owner(owner: &str) -> Option<Self> {
        let (model, id) = owner.split_once('/')?;
        Some(Self {
            model: model.parse().ok()?,
            id: id.to_string(),
        })
    }
}

#[derive(Resource, Default)]
pub struct Selected(pub Option<Element>);

#[derive(Resource, Default)]
pub enum Details {
    #[default]
    Nothing,
    Loading(Task<Result<ElementDetails, String>>),
    Ready(ElementDetails),
    Failed(String),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementDetails {
    id: String,
    label: Option<String>,
    ifc_class: String,
    storey: Option<String>,
    properties: BTreeMap<String, Property>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Property {
    display_value: Option<String>,
}

impl ElementDetails {
    fn rows(&self) -> impl Iterator<Item = (&str, &str)> {
        let general = [
            ("Class", Some(self.ifc_class.as_str())),
            ("Name", self.label.as_deref()),
            ("Storey", self.storey.as_deref()),
            ("GlobalId", Some(self.id.as_str())),
        ];
        let properties = self
            .properties
            .iter()
            .map(|(name, property)| (name.as_str(), property.display_value.as_deref()));
        general
            .into_iter()
            .chain(properties)
            .filter_map(|(name, value)| Some((name, value?)))
    }
}

#[derive(Component)]
struct Highlight;

#[derive(Resource)]
struct HighlightMaterial(Handle<StandardMaterial>);

pub fn plugin(app: &mut App) {
    app.add_plugins(EguiPlugin::default())
        .insert_resource(TileFeatureResolver(Some(std::sync::Arc::new(
            |model: &str, ids: &[&str]| ids.iter().map(|id| format!("{model}/{id}")).collect(),
        ))))
        .init_resource::<Selected>()
        .init_resource::<Details>()
        .add_message::<Action>()
        .add_systems(Startup, add_highlight_material)
        .add_systems(
            Update,
            (
                select.before(Tiles3dSet::Receive),
                (load_details, receive_details, highlight)
                    .chain()
                    .after(Tiles3dSet::Drive),
            ),
        )
        .add_systems(EguiPrimaryContextPass, show_panel);
}

fn add_highlight_material(mut commands: Commands, mut materials: ResMut<Assets<StandardMaterial>>) {
    commands.insert_resource(HighlightMaterial(materials.add(StandardMaterial {
        base_color: HIGHLIGHT,
        double_sided: true,
        cull_mode: None,
        depth_bias: 100.0,
        ..default()
    })));
}

fn select(
    mut actions: MessageReader<Action>,
    camera: Single<(&Camera, &GlobalTransform)>,
    tiles: Query<(
        &TilePickMesh,
        Option<&TileFeaturePick>,
        &GlobalTransform,
        &ViewVisibility,
    )>,
    mut selected: ResMut<Selected>,
) {
    let clicks = actions.read().filter_map(|action| match action {
        Action::Click(position) => Some(*position),
        _ => None,
    });
    let Some(position) = clicks.last() else {
        return;
    };
    let (camera, camera_transform) = *camera;
    let Ok(ray) = camera.viewport_to_world(camera_transform, position) else {
        return;
    };
    let nearest = tiles
        .iter()
        .filter(|(.., visible)| visible.get())
        .filter_map(|(mesh, features, transform, _)| {
            let to_tile = transform.affine().inverse();
            let (distance, triangle) = mesh.raycast(
                to_tile.transform_point3(ray.origin),
                to_tile.transform_vector3(*ray.direction),
            )?;
            Some((distance, triangle, features))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    selected.0 = nearest.and_then(|(distance, triangle, features)| {
        let features = features?;
        let feature = features.feature_of_triangle[triangle] as usize;
        let element = Element::from_owner(&features.owner_of_feature[feature])?;
        println!(
            "clicked {} at {:?}",
            element.id,
            ray.origin + *ray.direction * distance
        );
        Some(element)
    });
}

pub fn elements_url(tileset_url: &str, last_segment: &str) -> Result<Url, String> {
    let mut url = Url::parse(tileset_url).map_err(|error| error.to_string())?;
    let mut segments = url.path_segments().into_iter().flatten();
    let asset = segments
        .find(|segment| *segment == "assets")
        .and_then(|_| segments.next())
        .ok_or_else(|| {
            format!(
                "{} is not an asset of tiletopia",
                without_query(tileset_url)
            )
        })?
        .to_string();
    // tiletopia serves elements under /v1 and tilesets under /api/v1
    url.path_segments_mut()
        .map_err(|()| "the tileset url has no path")?
        .clear()
        .extend(["v1", "assets", &asset, "elements", last_segment]);
    Ok(url)
}

pub fn read_json<T: DeserializeOwned>(url: &Url) -> Result<T, String> {
    serde_json::from_str(&fetch(url.as_str())?)
        .map_err(|error| format!("{} has an unknown answer: {error}", url.path()))
}

fn load_details(selected: Res<Selected>, scene: Res<Scene>, mut details: ResMut<Details>) {
    if !selected.is_changed() {
        return;
    }
    *details = match &selected.0 {
        None => Details::Nothing,
        Some(element) => {
            let (url, id) = (scene.urls[element.model].clone(), element.id.clone());
            Details::Loading(
                IoTaskPool::get().spawn(async move { read_json(&elements_url(&url, &id)?) }),
            )
        }
    };
}

fn receive_details(mut details: ResMut<Details>) {
    let Details::Loading(task) = details.bypass_change_detection() else {
        return;
    };
    if let Some(answer) = block_on(poll_once(task)) {
        *details = match answer {
            Ok(element) => Details::Ready(element),
            Err(error) => Details::Failed(error),
        };
    }
}

fn highlight(
    mut commands: Commands,
    selected: Res<Selected>,
    material: Res<HighlightMaterial>,
    mut meshes: ResMut<Assets<Mesh>>,
    old: Query<Entity, With<Highlight>>,
    tiles: Query<(Entity, Ref<TileFeaturePick>, &TilePickMesh)>,
) {
    if selected.is_changed() {
        for entity in &old {
            commands.entity(entity).despawn();
        }
    }
    let Some(element) = &selected.0 else {
        return;
    };
    let owner = element.owner();
    for (tile, features, pick_mesh) in &tiles {
        if !selected.is_changed() && !features.is_added() {
            continue;
        }
        let Some(mesh) = element_mesh(&features, pick_mesh, &owner) else {
            continue;
        };
        commands.spawn((
            Highlight,
            ChildOf(tile),
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(material.0.clone()),
        ));
    }
}

fn element_mesh(features: &TileFeaturePick, pick_mesh: &TilePickMesh, owner: &str) -> Option<Mesh> {
    let feature = features
        .owner_of_feature
        .iter()
        .position(|candidate| candidate == owner)? as u32;
    let mut corners = Vec::new();
    pick_mesh.for_each_visible_triangle(|triangle, vertices| {
        if features.feature_of_triangle[triangle] == feature {
            corners.extend(vertices.map(|vertex| pick_mesh.positions()[vertex as usize]));
        }
    });
    (!corners.is_empty()).then(|| {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, corners)
        .with_computed_flat_normals()
    })
}

fn show_panel(
    mut contexts: EguiContexts,
    details: Res<Details>,
    mut actions: MessageWriter<Action>,
) -> Result {
    if matches!(*details, Details::Nothing) {
        return Ok(());
    }
    egui::Window::new("Element")
        .anchor(egui::Align2::RIGHT_TOP, [-12.0, 12.0])
        .max_width(PANEL_WIDTH)
        .vscroll(true)
        .show(contexts.ctx_mut()?, |ui| match &*details {
            Details::Nothing => {}
            Details::Loading(_) => {
                ui.label("Loading");
            }
            Details::Failed(error) => {
                ui.label(error);
            }
            Details::Ready(element) => {
                ui.horizontal(|ui| {
                    if ui.button("Hide").clicked() {
                        actions.write(Action::Hide);
                    }
                    if ui.button("Isolate").clicked() {
                        actions.write(Action::Isolate);
                    }
                });
                egui::Grid::new("rows")
                    .num_columns(2)
                    .max_col_width(PANEL_WIDTH / 2.0)
                    .striped(true)
                    .show(ui, |ui| {
                        for (name, value) in element.rows() {
                            ui.label(name);
                            ui.label(value);
                            ui.end_row();
                        }
                    });
            }
        });
    Ok(())
}

pub fn print_details(details: &Details) {
    match details {
        Details::Nothing => println!("no element"),
        Details::Loading(_) => println!("loading"),
        Details::Failed(error) => println!("failed: {error}"),
        Details::Ready(element) => {
            for (name, value) in element.rows() {
                println!("row {name}\t{value}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_element_url_keeps_the_key_and_encodes_the_id() {
        let url = elements_url(
            "http://h:3/api/v1/assets/7/tileset.json?tile_key=k",
            "0a$/?B",
        );
        assert_eq!(
            url.unwrap().as_str(),
            "http://h:3/v1/assets/7/elements/0a$%2F%3FB?tile_key=k"
        );
        assert!(elements_url("http://h/other/tileset.json", "0aB").is_err());
    }

    #[test]
    fn rows_leave_out_what_the_element_does_not_have() {
        let element: ElementDetails = serde_json::from_str(
            r#"{"id": "x", "label": null, "ifcClass": "IfcWall", "storey": "Level 1", "parentId": null,
                "properties": {"Pset.Rating": {"displayValue": "EI30", "value": "EI30", "units": null},
                               "Pset.Empty": {"displayValue": null, "value": null, "units": null}}}"#,
        )
        .unwrap();
        let rows: Vec<_> = element.rows().collect();
        assert_eq!(
            rows,
            [
                ("Class", "IfcWall"),
                ("Storey", "Level 1"),
                ("GlobalId", "x"),
                ("Pset.Rating", "EI30"),
            ]
        );
    }

    #[test]
    fn the_highlight_has_only_the_triangles_of_the_element() {
        let feature_of_triangle: std::sync::Arc<[u32]> = [0, 1, 1].into();
        let positions = (0..9).map(|x| [x as f32, (x % 3) as f32, 0.0]).collect();
        let mesh = TilePickMesh::from_parts(
            positions,
            Some((0..9).collect()),
            Some(feature_of_triangle.clone()),
            &[],
        );
        let features = TileFeaturePick {
            feature_of_triangle,
            owner_of_feature: ["0/slab".to_string(), "0/wall".to_string()].into(),
        };
        let vertices = |id| element_mesh(&features, &mesh, id).map(|mesh| mesh.count_vertices());
        assert_eq!(vertices("0/slab"), Some(3));
        assert_eq!(vertices("0/wall"), Some(6));
        assert_eq!(vertices("0/door"), None);
    }
}
