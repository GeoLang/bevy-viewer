mod elements;
mod picture;
mod placement;

use bevy::app::ScheduleRunnerPlugin;
use bevy::prelude::*;
use bevy::window::{ExitCondition, PrimaryWindow};
use bevy::winit::WinitPlugin;
use bevy_3d_tiles::geodesy::world_from_ecef;
use bevy_3d_tiles::{EcefOrigin, Tiles3dAttach, Tiles3dCamera, Tiles3dPlugin};
use bevy_egui::input::EguiWantsInput;
use bevy_panorbit_camera::{PanOrbitCamera, PanOrbitCameraPlugin};

use elements::Click;
use picture::Picture;
use placement::{Sphere, ecef_to_geodetic, enclosing_sphere, model_sphere, without_query};

const USAGE: &str = "usage: bevy-viewer [--picture FILE.png [--click X,Y]] TILESET_URL...";
const FIELD_OF_VIEW: f32 = std::f32::consts::FRAC_PI_4;
const DISTANCE_IN_RADII: f32 = 1.7;
const LONGEST_CLICK_MOVE: f32 = 4.0;

struct Arguments {
    urls: Vec<String>,
    picture: Option<Picture>,
}

#[derive(Resource)]
struct Scene {
    urls: Vec<String>,
    // in the world of bevy: east, up, south, in metres from the first model
    sphere: Sphere,
}

#[derive(Component)]
struct Model {
    url: String,
}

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
            .add_systems(Startup, spawn_window_camera)
            .add_systems(Update, click_in_window),
        Some(picture) => app
            .add_plugins(plugins.disable::<WinitPlugin>().set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            }))
            .add_plugins(ScheduleRunnerPlugin::default())
            .add_plugins(picture::plugin(picture)),
    };
    app.add_plugins((Tiles3dPlugin, elements::plugin))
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
    let mut path = None;
    let mut click = None;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--picture" => path = Some(arguments.next().ok_or(USAGE)?),
            "--click" => click = Some(arguments.next().and_then(pixel).ok_or(USAGE)?),
            option if option.starts_with('-') => return Err(USAGE.into()),
            _ => urls.push(argument),
        }
    }
    if urls.is_empty() {
        return Err(USAGE.into());
    }
    let picture = match (path, click) {
        (Some(path), click) => Some(Picture { path, click }),
        (None, None) => None,
        (None, Some(_)) => return Err(USAGE.into()),
    };
    Ok(Arguments { urls, picture })
}

fn pixel(text: String) -> Option<Vec2> {
    let (x, y) = text.split_once(',')?;
    Some(Vec2::new(x.parse().ok()?, y.parse().ok()?))
}

fn open_models(
    mut commands: Commands,
    scene: Res<Scene>,
    mut attach: MessageWriter<Tiles3dAttach>,
) {
    for url in &scene.urls {
        let anchor = commands
            .spawn((
                Model { url: url.clone() },
                Transform::IDENTITY,
                Visibility::default(),
            ))
            .id();
        attach.write(Tiles3dAttach {
            anchor,
            url: url.clone(),
            label: without_query(url).into(),
            flat_normals: true,
            // features without an element get this id
            owner_id: Some(String::new()),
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

fn click_in_window(
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    egui: Res<EguiWantsInput>,
    mut pressed_at: Local<Option<Vec2>>,
    mut clicks: MessageWriter<Click>,
) {
    let position = window.cursor_position();
    if mouse.just_pressed(MouseButton::Left) {
        *pressed_at = position.filter(|_| !egui.wants_any_pointer_input());
    }
    if mouse.just_released(MouseButton::Left)
        && let (Some(pressed), Some(released)) = (pressed_at.take(), position)
        && pressed.distance(released) < LONGEST_CLICK_MOVE
    {
        clicks.write(Click(released));
    }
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
        let arguments = read(&[
            "http://a",
            "--click",
            "3,4.5",
            "--picture",
            "b.png",
            "http://c",
        ])
        .unwrap();
        assert_eq!(arguments.urls, ["http://a", "http://c"]);
        let picture = arguments.picture.unwrap();
        assert_eq!(picture.path, "b.png");
        assert_eq!(picture.click, Some(Vec2::new(3.0, 4.5)));
        for wrong in [
            &[][..],
            &["--picture"],
            &["--other", "http://a"],
            &["--click", "3,4", "http://a"],
            &["--picture", "b.png", "--click", "3", "http://a"],
        ] {
            assert!(read(wrong).is_err());
        }
    }
}
