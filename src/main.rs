mod picture;
mod placement;

use bevy::app::ScheduleRunnerPlugin;
use bevy::prelude::*;
use bevy::window::ExitCondition;
use bevy::winit::WinitPlugin;
use bevy_3d_tiles::geodesy::world_from_ecef;
use bevy_3d_tiles::{EcefOrigin, Tiles3dAttach, Tiles3dCamera, Tiles3dPlugin};
use bevy_panorbit_camera::{PanOrbitCamera, PanOrbitCameraPlugin};

use placement::{Sphere, ecef_to_geodetic, enclosing_sphere, model_sphere, without_query};

const USAGE: &str = "usage: bevy-viewer [--picture FILE.png] TILESET_URL...";
const FIELD_OF_VIEW: f32 = std::f32::consts::FRAC_PI_4;
const DISTANCE_IN_RADII: f32 = 1.7;

struct Arguments {
    urls: Vec<String>,
    picture: Option<String>,
}

#[derive(Resource)]
struct Scene {
    urls: Vec<String>,
    // in the world of bevy: east, up, south, in metres from the first model
    sphere: Sphere,
}

#[derive(Component)]
struct Model;

fn main() -> Result<AppExit, String> {
    let Arguments { urls, picture } = read_arguments(std::env::args().skip(1))?;
    let models = urls
        .iter()
        .map(|url| model_sphere(url))
        .collect::<Result<Vec<Sphere>, String>>()?;
    let origin = ecef_to_geodetic(models[0].center);
    let world = world_from_ecef(origin.latitude, origin.longitude, origin.height);
    let placed: Vec<Sphere> = models
        .iter()
        .map(|model| Sphere {
            center: world.transform_point3(model.center),
            radius: model.radius,
        })
        .collect();
    for (url, model) in urls.iter().zip(&placed) {
        println!(
            "{} at {:.3}, radius {:.1} m",
            without_query(url),
            model.center,
            model.radius
        );
    }

    let mut app = App::new();
    let plugins = DefaultPlugins.build();
    match picture {
        None => app
            .add_plugins(plugins.set(WindowPlugin {
                primary_window: Some(Window {
                    title: "GeoLang viewer".into(),
                    ..default()
                }),
                ..default()
            }))
            .add_plugins(PanOrbitCameraPlugin)
            .add_systems(Startup, spawn_window_camera),
        Some(path) => app
            .add_plugins(plugins.disable::<WinitPlugin>().set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            }))
            .add_plugins(ScheduleRunnerPlugin::default())
            .add_plugins(picture::plugin(path)),
    };
    app.add_plugins(Tiles3dPlugin)
        .insert_resource(ClearColor(Color::srgb(0.85, 0.89, 0.94)))
        .insert_resource(EcefOrigin {
            world_from_ecef: Some(world),
        })
        .insert_resource(Scene {
            urls,
            sphere: enclosing_sphere(&placed),
        })
        .add_systems(Startup, open_models);
    Ok(app.run())
}

fn read_arguments(mut arguments: impl Iterator<Item = String>) -> Result<Arguments, String> {
    let mut urls = Vec::new();
    let mut picture = None;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--picture" => picture = Some(arguments.next().ok_or(USAGE)?),
            option if option.starts_with('-') => return Err(USAGE.into()),
            _ => urls.push(argument),
        }
    }
    if urls.is_empty() {
        return Err(USAGE.into());
    }
    Ok(Arguments { urls, picture })
}

fn open_models(
    mut commands: Commands,
    scene: Res<Scene>,
    mut attach: MessageWriter<Tiles3dAttach>,
) {
    for url in &scene.urls {
        let anchor = commands
            .spawn((Model, Transform::IDENTITY, Visibility::default()))
            .id();
        attach.write(Tiles3dAttach {
            anchor,
            url: url.clone(),
            label: without_query(url).into(),
            flat_normals: true,
            ..default()
        });
    }
    commands.spawn((
        DirectionalLight {
            illuminance: 8_000.0,
            ..default()
        },
        Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, -0.9, 0.4, 0.0)),
    ));
}

fn spawn_window_camera(mut commands: Commands, scene: Res<Scene>) {
    commands.spawn((
        camera(&scene.sphere),
        PanOrbitCamera {
            focus: scene.sphere.center.as_vec3(),
            ..default()
        },
    ));
}

fn camera(sphere: &Sphere) -> impl Bundle {
    let focus = sphere.center.as_vec3();
    let distance = sphere.radius as f32 * DISTANCE_IN_RADII;
    let from_focus = Vec3::new(0.55, 0.5, 0.67).normalize() * distance;
    (
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: FIELD_OF_VIEW,
            far: distance * 100.0,
            ..default()
        }),
        Transform::from_translation(focus + from_focus).looking_at(focus, Vec3::Y),
        AmbientLight {
            brightness: 400.0,
            ..default()
        },
        Tiles3dCamera,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(arguments: &[&str]) -> Result<Arguments, String> {
        read_arguments(arguments.iter().map(|argument| argument.to_string()))
    }

    #[test]
    fn urls_and_the_picture_are_read_in_any_order() {
        let arguments = read(&["http://a", "--picture", "b.png", "http://c"]).unwrap();
        assert_eq!(arguments.urls, ["http://a", "http://c"]);
        assert_eq!(arguments.picture.as_deref(), Some("b.png"));
        for wrong in [&[][..], &["--picture"], &["--other", "http://a"]] {
            assert!(read(wrong).is_err());
        }
    }
}
