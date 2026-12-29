# bevy-viewer

Desktop viewer for 3D Tiles from [tiletopia](https://github.com/GeoLang/tiletopia), built with Bevy and our fork of [bevy_3d_tiles](https://github.com/GeoLang/bevy_3d_tiles).

```sh
cargo run --release -- 'https://<host>/api/v1/assets/<id>/tileset.json?tile_key=<key>'
```

Several URLs open together, each at its own position on the earth. A tileset without a position is refused. Drag with the left button to turn, with the right button to move, and scroll to zoom. Click an element of a model to highlight it and to list its class, name and properties. The panel has buttons to hide the element or to isolate it. The search finds elements by name, class, GlobalId or property value in all open models, and `wall*` finds every word that starts with wall.

`--picture FILE.png` opens no window. It saves a picture once every model is drawn and no new tile has come for 3 seconds, and fails after 90 seconds. `--steps 'click:640,360;isolate'` does these steps first and prints what they show. The steps are `click:X,Y` in pixels of the 1280 by 720 picture, `hide`, `isolate`, `show-all`, `search:TEXT` and `pick:N` for a search result, counted from 0.

Building on Linux needs the Wayland headers: `wayland-devel` on Fedora, `libwayland-dev` on Debian and Ubuntu.
