# Changes

The version is in `Cargo.toml` and `signin/Cargo.toml`, and a release has the tag `v` and that number. While it begins with 0, settings may still change between versions.

## 0.2.4, 1 January 2027

- **Updates from Settings:** Desktop Settings > Lumra looks for a newer version and installs it. Lumra goes online only when you click Check Now or Update, or once a day when you switch that on. What it downloads has to match its checksum, and the earlier version comes back when the new one does not start.
- File Explorer keeps its name. With a folder in the Start menu, such as that of the Windows SDK, it had the name of that folder.
- The ⌘ menu has Software Update..., and a blue dot beside ⌘ tells when a newer version waits.
- The Windows key closes Windows' own Start menu when that is open, for example after a full-screen game put itself away. Before, all apps opened beside it.

## 0.2.3, 1 January 2027

- **Badges on Dock icons:** a red number shows how many notifications of an app came since you last had it in front. Settings > Dock switches it off.
- **A welcome window** after installing, and a list of what is new after each update.
- **Desktop Settings > Lumra** shows the version, what is new, and uninstalls. The download is no longer needed for that. Uninstalling also removes `badges.txt` and `welcome.txt`.
- One click on a Dock icon brings all windows of the app to the front. A click on the app in front lists its windows.
- The icons on the desktop stay in place when hiding of the Dock is switched, with the Dock at the bottom.
- Lumra's own banners no longer read Windows' list of notifications every second while nothing new comes.
- Installing and uninstalling no longer stumble over the Lumra of somebody else who is signed in on the same PC.

## 0.2.2, 31 December 2026

- Clicks above and beside the Dock reach your windows and the desktop.
- A hidden Dock stays while the mouse rests on it, also on a slow PC.
- Task Manager and other programs that run as administrator work from the Dock.

## 0.2.1, 31 December 2026

- The Dock and the Island come back when something covered the whole screen while Lumra started.
- The genie effect keeps the edges and letters of a window smooth.

## 0.2.0, 30 December 2026

mac-shell is now **Lumra**, and Mac sign-in is **Lumra Sign-in**.

- Files, Overview and Island are the new names of the window for files, of all windows at once, and of the pill in the menu bar. Files has a new icon.
- `Install.cmd` brings your settings, pins, notes and wallpaper along from mac-shell, and `signin install` takes the page with the old name out. Nothing has to be uninstalled first.
- The folder is now `%USERPROFILE%\.config\lumra`, and commands start with `lumra` in place of `mac-shell`.

## 0.1.0, 29 December 2026

The first release, under the name mac-shell. Some parts have other names here than they had then.

- The desktop: menu bar, Island, Dock with folders, search in files on all drives, app grid, Overview, app switcher, Control Center, Notification Center and banners, widgets, Files, Preview, Activity Monitor, lock screen, game mode and a settings window.
- The sign-in page, as a program of its own.
