use std::collections::BTreeMap;

use bevy::asset::RenderAssetUsages;
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;
use bevy::tasks::{IoTaskPool, Task, block_on, poll_once};
use bevy_3d_tiles::{
    TileFeaturePick, TileFeatureResolver, TileGeometry, TilePickMesh, Tiles3dSets,
};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};
use reqwest::Url;
use serde::Deserialize;

use crate::Model;
use crate::placement::{fetch, without_query};

const HIGHLIGHT: Color = Color::srgb(1.0, 0.55, 0.0);
const PANEL_WIDTH: f32 = 340.0;

#[derive(Message)]
pub struct Click(pub Vec2);

#[derive(Clone, Debug)]
struct Element {
    set_id: u64,
    id: String,
    clicked_point: Vec3,
}

#[derive(Resource, Default)]
struct Selected(Option<Element>);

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
            |_: &str, ids: &[&str]| ids.iter().map(|id| id.to_string()).collect(),
        ))))
        .init_resource::<Selected>()
        .init_resource::<Details>()
        .add_message::<Click>()
        .add_systems(Startup, add_highlight_material)
        .add_systems(Update, (select, highlight, receive_details).chain())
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
    mut clicks: MessageReader<Click>,
    camera: Single<(&Camera, &GlobalTransform)>,
    tiles: Query<(
        &TilePickMesh,
        Option<&TileFeaturePick>,
        &TileGeometry,
        &GlobalTransform,
        &ViewVisibility,
    )>,
    models: Query<(Entity, &Model)>,
    sets: Res<Tiles3dSets>,
    mut selected: ResMut<Selected>,
    mut details: ResMut<Details>,
) {
    let Some(Click(position)) = clicks.read().last() else {
        return;
    };
    let (camera, camera_transform) = *camera;
    let Ok(ray) = camera.viewport_to_world(camera_transform, *position) else {
        return;
    };
    let nearest = tiles
        .iter()
        .filter(|(.., visible)| visible.get())
        .filter_map(|(mesh, features, tile, transform, _)| {
            let to_tile = transform.affine().inverse();
            let (distance, triangle) = mesh.raycast(
                to_tile.transform_point3(ray.origin),
                to_tile.transform_vector3(*ray.direction),
            )?;
            Some((distance, triangle, features, tile.set_id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    selected.0 = nearest.and_then(|(distance, triangle, features, set_id)| {
        let features = features?;
        let feature = features.feature_of_triangle[triangle] as usize;
        let id = features.owner_of_feature[feature].clone();
        (!id.is_empty()).then(|| Element {
            set_id,
            id,
            clicked_point: ray.origin + *ray.direction * distance,
        })
    });
    *details = match &selected.0 {
        None => Details::Nothing,
        Some(element) => {
            let (_, model) = models
                .iter()
                .find(|(anchor, _)| sets.set_id_for_anchor(*anchor) == Some(element.set_id))
                .expect("a drawn tile belongs to a model");
            let (url, id) = (model.url.clone(), element.id.clone());
            println!("clicked {} at {:?}", element.id, element.clicked_point);
            Details::Loading(IoTaskPool::get().spawn(async move { read_details(&url, &id) }))
        }
    };
}

fn element_url(tileset_url: &str, element_id: &str) -> Result<Url, String> {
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
        .extend(["v1", "assets", &asset, "elements", element_id]);
    Ok(url)
}

fn read_details(tileset_url: &str, element_id: &str) -> Result<ElementDetails, String> {
    let url = element_url(tileset_url, element_id)?;
    serde_json::from_str(&fetch(url.as_str())?)
        .map_err(|error| format!("{} is not an element: {error}", url.path()))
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
    tiles: Query<(Entity, Ref<TileFeaturePick>, &TilePickMesh, &TileGeometry)>,
) {
    if selected.is_changed() {
        for entity in &old {
            commands.entity(entity).despawn();
        }
    }
    let Some(element) = &selected.0 else {
        return;
    };
    for (tile, features, pick_mesh, geometry) in &tiles {
        let is_new = selected.is_changed() || features.is_added();
        if !is_new || geometry.set_id != element.set_id {
            continue;
        }
        let Some(mesh) = element_mesh(&features, pick_mesh, &element.id) else {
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

fn element_mesh(
    features: &TileFeaturePick,
    pick_mesh: &TilePickMesh,
    element_id: &str,
) -> Option<Mesh> {
    let feature = features
        .owner_of_feature
        .iter()
        .position(|owner| owner == element_id)? as u32;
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

fn show_panel(mut contexts: EguiContexts, details: Res<Details>) -> Result {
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
        let url = element_url(
            "http://h:3/api/v1/assets/7/tileset.json?tile_key=k",
            "0a$/?B",
        );
        assert_eq!(
            url.unwrap().as_str(),
            "http://h:3/v1/assets/7/elements/0a$%2F%3FB?tile_key=k"
        );
        assert!(element_url("http://h/other/tileset.json", "0aB").is_err());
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
            owner_of_feature: ["slab".to_string(), "wall".to_string()].into(),
        };
        let vertices = |id| element_mesh(&features, &mesh, id).map(|mesh| mesh.count_vertices());
        assert_eq!(vertices("slab"), Some(3));
        assert_eq!(vertices("wall"), Some(6));
        assert_eq!(vertices("door"), None);
    }
}
