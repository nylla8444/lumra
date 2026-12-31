# Changes

The version is in `Cargo.toml` and `signin/Cargo.toml`, and a release has the tag `v` and that number. While it begins with 0, settings may still change between versions.

## Not released yet

- **A setup with a window**: one file that installs, updates and removes Lumra, with a switch for everything it changes in Windows. Lumra is now in Windows' list of installed apps. The zip with the scripts is still there.
- **Icons as on a Mac**, in Desktop Settings, Appearance: downloads the icons of MacTahoe from GitHub once and uses them for the apps that have one, light and dark. They are not in the installer.
- Your own icons for any app go into the folder `icons` in the settings folder, as PNG, SVG, ICNS or ICO.
- All other icons follow dark mode too: the tile is dark, white backgrounds are taken out, and black logos turn light.
- Icons that are rounded squares themselves fill the tile, and small old icons lose the thin frame that Windows draws around them.

## 0.2.0, 30 December 2026

mac-shell is now **Lumra**, and Mac sign-in is **Lumra Sign-in**.

- Files, Overview and Island are the new names of the window for files, of all windows at once, and of the pill in the menu bar. Files has a new icon.
- `Install.cmd` brings your settings, pins, notes and wallpaper along from mac-shell, and `signin install` takes the page with the old name out. Nothing has to be uninstalled first.
- The folder is now `%USERPROFILE%\.config\lumra`, and commands start with `lumra` in place of `mac-shell`.

## 0.1.0, 29 December 2026

The first release, under the name mac-shell. Some parts have other names here than they had then.

- The desktop: menu bar, Island, Dock with folders, search in files on all drives, app grid, Overview, app switcher, Control Center, Notification Center and banners, widgets, Files, Preview, Activity Monitor, lock screen, game mode and a settings window.
- The sign-in page, as a program of its own.
