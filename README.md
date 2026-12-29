# bevy-viewer

Desktop viewer for 3D Tiles from [tiletopia](https://github.com/GeoLang/tiletopia), built with Bevy and our fork of [bevy_3d_tiles](https://github.com/GeoLang/bevy_3d_tiles).

```sh
cargo run --release -- 'https://<host>/api/v1/assets/<id>/tileset.json?tile_key=<key>'
```

Several URLs open together, each at its own position on the earth. A tileset without a position is refused. Drag with the left button to turn, with the right button to move, and scroll to zoom. Click an element of a model to highlight it and to list its class, name and properties.

`--picture FILE.png` opens no window. It saves a picture once every model is drawn and no new tile has come for 3 seconds, and fails after 60 seconds. `--click X,Y` clicks that pixel of the 1280 by 720 picture first, and prints the element's rows.

Building on Linux needs the Wayland headers: `wayland-devel` on Fedora, `libwayland-dev` on Debian and Ubuntu.
