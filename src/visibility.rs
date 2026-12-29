use std::collections::HashSet;

use bevy::prelude::*;
use bevy_3d_tiles::{HiddenTileFeatures, TileFeaturePick, Tiles3dSet};

use crate::elements::{Action, Selected};

#[derive(Resource, Default)]
pub struct ElementVisibility {
    hidden: HashSet<String>,
    isolated: Option<String>,
}

impl ElementVisibility {
    pub fn everything_is_shown(&self) -> bool {
        self.hidden.is_empty() && self.isolated.is_none()
    }

    pub fn show(&mut self, owner: &str) {
        self.hidden.remove(owner);
        if self.isolated.as_deref() != Some(owner) {
            self.isolated = None;
        }
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<ElementVisibility>().add_systems(
        Update,
        (
            change_visibility.before(Tiles3dSet::Receive),
            hide_elements
                .after(Tiles3dSet::Receive)
                .before(Tiles3dSet::Drive),
        ),
    );
}

fn change_visibility(
    mut actions: MessageReader<Action>,
    mut selected: ResMut<Selected>,
    mut visibility: ResMut<ElementVisibility>,
) {
    for action in actions.read() {
        match action {
            Action::Hide => {
                if let Some(element) = selected.0.take() {
                    visibility.hidden.insert(element.owner());
                }
            }
            Action::Isolate => {
                if let Some(element) = &selected.0 {
                    visibility.isolated = Some(element.owner());
                }
            }
            Action::ShowAll => *visibility = ElementVisibility::default(),
            Action::Click(_) | Action::Search(_) | Action::Pick(_) => {}
        }
    }
}

fn hide_elements(
    visibility: Res<ElementVisibility>,
    tiles: Query<Ref<TileFeaturePick>>,
    mut hidden: ResMut<HiddenTileFeatures>,
) {
    let is_changed = visibility.is_changed();
    if is_changed {
        hidden.0.clone_from(&visibility.hidden);
    }
    let Some(isolated) = &visibility.isolated else {
        return;
    };
    for tile in &tiles {
        if is_changed || tile.is_added() {
            let others = tile.owner_of_feature.iter().filter(|id| *id != isolated);
            hidden.0.extend(others.cloned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elements::Element;

    fn tile(owners: &[&str]) -> TileFeaturePick {
        TileFeaturePick {
            feature_of_triangle: [].into(),
            owner_of_feature: owners.iter().map(|owner| owner.to_string()).collect(),
        }
    }

    fn hidden(app: &App) -> Vec<&str> {
        let hidden = &app.world().resource::<HiddenTileFeatures>().0;
        let mut hidden: Vec<&str> = hidden.iter().map(String::as_str).collect();
        hidden.sort();
        hidden
    }

    fn act(app: &mut App, selected: &str, action: Action) {
        app.world_mut().resource_mut::<Selected>().0 = Element::from_owner(selected);
        app.world_mut().write_message(action);
        app.update();
    }

    #[test]
    fn hidden_and_isolated_elements_stay_so_when_tiles_arrive() {
        let mut app = App::new();
        app.add_plugins(plugin)
            .add_message::<Action>()
            .init_resource::<Selected>()
            .init_resource::<HiddenTileFeatures>();
        app.world_mut()
            .spawn(tile(&["0", "0/wall", "0/door", "1/wall"]));

        act(&mut app, "0/door", Action::Hide);
        assert_eq!(hidden(&app), ["0/door"]);
        assert!(app.world().resource::<Selected>().0.is_none());

        act(&mut app, "0/wall", Action::Isolate);
        assert_eq!(hidden(&app), ["0", "0/door", "1/wall"]);

        app.world_mut().spawn(tile(&["0/wall", "0/roof"]));
        app.update();
        assert_eq!(hidden(&app), ["0", "0/door", "0/roof", "1/wall"]);

        app.world_mut()
            .resource_mut::<ElementVisibility>()
            .show("0/roof");
        app.update();
        assert_eq!(hidden(&app), ["0/door"]);

        act(&mut app, "0/wall", Action::ShowAll);
        assert!(hidden(&app).is_empty());
    }
}
