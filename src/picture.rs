use std::collections::HashSet;
use std::time::Duration;

use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};
use bevy_3d_tiles::{TileGeometry, Tiles3dSets};

use crate::{Model, Scene, camera};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const TIME_WITHOUT_A_NEW_TILE: Duration = Duration::from_secs(3);
const LONGEST_WAIT: Duration = Duration::from_secs(60);

#[derive(Resource)]
struct Picture {
    path: String,
    image: Handle<Image>,
}

#[derive(Default)]
struct Progress {
    tiles: usize,
    changed_at: Duration,
    taken: bool,
}

pub fn plugin(path: String) -> impl Plugin {
    move |app: &mut App| {
        let path = path.clone();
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
                commands.insert_resource(Picture {
                    path: path.clone(),
                    image,
                });
            },
        )
        .add_systems(Update, take_when_loaded);
    }
}

fn take_when_loaded(
    mut commands: Commands,
    time: Res<Time<Real>>,
    picture: Res<Picture>,
    sets: Res<Tiles3dSets>,
    models: Query<Entity, With<Model>>,
    tiles: Query<&TileGeometry>,
    mut progress: Local<Progress>,
) {
    if progress.taken {
        return;
    }
    let now = time.elapsed();
    let count = tiles.iter().count();
    if count != progress.tiles {
        progress.tiles = count;
        progress.changed_at = now;
    }
    let drawn: HashSet<u64> = tiles.iter().map(|tile| tile.set_id).collect();
    let every_model_is_drawn = models.iter().all(|model| {
        sets.set_id_for_anchor(model)
            .is_some_and(|set| drawn.contains(&set))
    });
    if every_model_is_drawn && now - progress.changed_at > TIME_WITHOUT_A_NEW_TILE {
        progress.taken = true;
        println!("{count} meshes");
        commands
            .spawn(Screenshot::image(picture.image.clone()))
            .observe(save_to_disk(picture.path.clone()))
            .observe(
                |_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                    exit.write(AppExit::Success);
                },
            );
    } else if now > LONGEST_WAIT {
        panic!(
            "not every model was drawn after {} s",
            LONGEST_WAIT.as_secs()
        );
    }
}
