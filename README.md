# Huss 🎨

Make pics, videos and YouTube thumbnails of your League and Deadlock skins.

## Download ⬇️

Get **Huss-Setup.exe** from [Releases](https://github.com/oldeeey/Huss/releases/latest) and open it.

If Windows blocks it, click **More info** then **Run anyway**.

The app updates by itself.

## How to use 🎮

Drop a skin on the app (`.fantome`, `.zip` or `.vpk`), then pick Picture, Thumbnail or Video.

Video needs After Effects and the templates in `%APPDATA%\SkinShot Studio\Templates`.

## Build 🛠️

```powershell
powershell -ExecutionPolicy Bypass -File scripts/build-engine.ps1 -Release
cargo run -p huss
```

## License 📄

MIT. Not made by Riot or Valve.
