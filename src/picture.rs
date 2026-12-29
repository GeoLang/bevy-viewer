use std::collections::HashSet;
use std::time::Duration;

use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};
use bevy_3d_tiles::{TileGeometry, Tiles3dSets};

use crate::elements::{Click, Details, print_details};
use crate::{Model, Scene, camera};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const TIME_WITHOUT_A_NEW_TILE: Duration = Duration::from_secs(3);
const TIME_AFTER_CLICK: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct Picture {
    pub path: String,
    pub click: Option<Vec2>,
}

#[derive(Resource)]
struct Target {
    picture: Picture,
    image: Handle<Image>,
}

#[derive(Default)]
struct Seen {
    tiles: usize,
    changed_at: Duration,
}

#[derive(Default)]
struct Progress {
    clicked_at: Option<Duration>,
    taken: bool,
}

pub fn plugin(picture: Picture) -> impl Plugin {
    move |app: &mut App| {
        let picture = picture.clone();
        app.add_systems(
            Startup,
            move |mut commands: Commands, scene: Res<Scene>, mut images: ResMut<Assets<Image>>| {
                let mut image =
                    Image::new_target_texture(WIDTH, HEIGHT, TextureFormat::Rgba8UnormSrgb, None);
                image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
                let image = images.add(image);
                commands.spawn((
                    camera(&scene.sphere),
                    RenderTarget::Image(image.clone().into()),
                ));
                commands.insert_resource(Target {
                    picture: picture.clone(),
                    image,
                });
            },
        )
        .add_systems(Update, (click_and_take.run_if(is_loaded), give_up));
    }
}

fn is_loaded(
    time: Res<Time<Real>>,
    sets: Res<Tiles3dSets>,
    models: Query<Entity, With<Model>>,
    tiles: Query<&TileGeometry>,
    mut seen: Local<Seen>,
) -> bool {
    let now = time.elapsed();
    let count = tiles.iter().count();
    if count != seen.tiles {
        *seen = Seen {
            tiles: count,
            changed_at: now,
        };
    }
    let drawn: HashSet<u64> = tiles.iter().map(|tile| tile.set_id).collect();
    let every_model_is_drawn = models.iter().all(|model| {
        sets.set_id_for_anchor(model)
            .is_some_and(|set| drawn.contains(&set))
    });
    every_model_is_drawn && now - seen.changed_at > TIME_WITHOUT_A_NEW_TILE
}

fn click_and_take(
    mut commands: Commands,
    time: Res<Time<Real>>,
    target: Res<Target>,
    details: Res<Details>,
    tiles: Query<&TileGeometry>,
    mut clicks: MessageWriter<Click>,
    mut progress: Local<Progress>,
) {
    if progress.taken {
        return;
    }
    let now = time.elapsed();
    if let Some(position) = target.picture.click {
        let clicked_at = *progress.clicked_at.get_or_insert_with(|| {
            clicks.write(Click(position));
            now
        });
        if now - clicked_at < TIME_AFTER_CLICK || matches!(*details, Details::Loading(_)) {
            return;
        }
        print_details(&details);
    }
    progress.taken = true;
    println!("{} meshes", tiles.iter().count());
    commands
        .spawn(Screenshot::image(target.image.clone()))
        .observe(save_to_disk(target.picture.path.clone()))
        .observe(
            |_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                exit.write(AppExit::Success);
            },
        );
}

fn give_up(time: Res<Time<Real>>) {
    assert!(
        time.elapsed() < LONGEST_WAIT,
        "no picture after {} s",
        LONGEST_WAIT.as_secs()
    );
}
