# Huss

🎨 Make pictures, videos and YouTube thumbnails of League of Legends and Deadlock custom skins. You don't need to open the game.

## ⬇️ Download

1. Go to the [Releases](https://github.com/oldeeey/Huss/releases/latest) page.
2. Get **Huss-Setup.exe** and open it.
3. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**.

🔄 Huss updates by itself. When a new version is ready, a **Restart to update** button shows up at the top. Click the version number to see what is new.

## ✨ What it does

- 📂 **Open a skin:** drop a `.fantome`, `.modpkg` or `.zip` (League) or a `.vpk` (Deadlock) on the window.
- 📸 **Picture:** pose the character, move the camera, set the light and save a PNG with no background.
- 🖼️ **Thumbnail:** put the character in a thumbnail. Change the text, fonts, colors and the shape behind it, then save it.
- 🎬 **Video:** pick a map, a camera move and an animation, then send it to After Effects.

## 💻 What you need

- Windows 10 or 11 (64-bit).
- For Video: Adobe After Effects and the Huss templates.

### 📁 Templates folder (Video)

Huss looks for the templates (`Spotlight Template`, `Deadlock Template`, `Tools\Ability Bar`) here:

```
%APPDATA%\SkinShot Studio\Templates
```

To use another folder, make the file `%APPDATA%\SkinShot Studio\paths.json`:

```json
{ "templates": "D:\\Path\\To\\Templates" }
```

## 🛠️ Build it yourself

You need [Rust](https://rustup.rs) and [wasm-pack](https://rustwasm.github.io/wasm-pack/).

```powershell
powershell -ExecutionPolicy Bypass -File scripts/build-engine.ps1 -Release
cargo run -p huss
```

To make a new release, see [docs/port/RELEASING.md](docs/port/RELEASING.md).

## ❤️ Thanks

- [Tauri](https://tauri.app) and [wgpu](https://wgpu.rs) (MIT / Apache 2.0)
- [ValveResourceFormat](https://github.com/ValveResourceFormat/ValveResourceFormat) (MIT), for some Deadlock skins
- [Hugeicons](https://hugeicons.com) free icons (MIT)

## 📄 License

MIT. See [LICENSE](LICENSE).

League of Legends belongs to Riot Games and Deadlock belongs to Valve. Huss is not made by or linked to either of them.
