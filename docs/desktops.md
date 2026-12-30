# Bennu on your desktop

[简体中文](desktops.zh-CN.md)

What works as soon as Bennu is installed, and what takes a line or two of configuration, desktop by desktop.

- [Every desktop](#every-desktop)
- [KDE Plasma](#kde-plasma)
- [GNOME](#gnome)
- [niri, sway, Hyprland](#niri-sway-hyprland)

## Every desktop

### Light and dark, accent color, animations

- **Light and dark**: follows the system by default. Every window changes the moment the system does.
- **Accent color**: pick "System accent" among the color schemes in Settings → Appearance to use the color chosen in your system. It changes live too.
- **Animations**: turned off in the system, turned off in Bennu.

### Default file manager

```bash
xdg-mime default bennu.desktop inode/directory
```

"Show in folder" in browsers and download tools goes a different way: it calls whichever program registered `org.freedesktop.FileManager1`. Bennu answers while it is running. To have Bennu answer when it is not running as well, create `~/.local/share/dbus-1/services/org.freedesktop.FileManager1.service`:

```ini
[D-BUS Service]
Name=org.freedesktop.FileManager1
Exec=/usr/bin/bennu --activation-service
```

It takes effect the next time you log in. A file in your own folder wins over the ones other file managers install system-wide; delete it to go back.

### Commands to bind to keys

| Command | What it does |
|---|---|
| `bennu --toggle` | Closes the window if it is in front, otherwise brings it to the front, starting Bennu if needed |
| `bennu --show` / `bennu --hide` | Only brings it up / only closes it |
| `bennu --box` | Opens the [super box](super-box.md) (in Chinese) |
| `bennu --search invoice` | Opens the window and searches every indexed location for the text |

### Open and save dialogs

To make browsers, Flatpak apps and others use Bennu's window, see [File chooser](filechooser-portal.md) (in Chinese).

## KDE Plasma

- **Search**: KRunner and the application menu find the files Bennu has indexed, by name and by content. Each result has a "Show in folder" button. To turn it off, disable Bennu in the KRunner settings.
- **Task bar**: copying, moving, compressing and the like show their progress on the icon once they take more than half a second. Right-click the icon for "New Window".
- **Cut and paste**: cutting in Dolphin and pasting in Bennu moves the files, and the other way round.

## GNOME

- **Search**: type in the overview to see the files Bennu has indexed. Click the Bennu icon to the left of the results to go on searching in Bennu. Order and on/off are under Settings → Search.
- **Dock**: with Dash to Dock or Ubuntu Dock, the icon shows progress. GNOME's own dash does not show progress.

## niri, sway, Hyprland

### Keys

Press once to bring Bennu up, again to put it away.

niri (`~/.config/niri/config.kdl`):

```kdl
binds {
    Mod+E { spawn "bennu" "--toggle"; }
    Mod+Alt+Space { spawn "bennu" "--box"; }
}
```

sway (`~/.config/sway/config`):

```
bindsym $mod+e exec bennu --toggle
bindsym $mod+Mod1+space exec bennu --box
focus_on_window_activation focus
```

Hyprland (`~/.config/hypr/hyprland.lua`):

```lua
hl.bind("SUPER + E", hl.dsp.exec_cmd("bennu --toggle"))
hl.bind("SUPER + ALT + Space", hl.dsp.exec_cmd("bennu --box"))
hl.config({ misc = { focus_on_activate = true } })
```

Keep the last line for sway and Hyprland: by default they do not let a window that is already open come to the front, they only mark it as urgent.

### Blue windows on niri

niri draws its focus ring as a solid block behind the window, and Bennu's windows are translucent, so the color shows through. This rule draws only the edge:

```kdl
window-rule {
    match app-id="^bennu$"
    draw-border-with-background false
}
```

### Light and dark, accent color

Install `xdg-desktop-portal-gtk` and use `gsettings`. GTK programs and Bennu change together:

```bash
gsettings set org.gnome.desktop.interface color-scheme prefer-dark     # "default" for light
gsettings set org.gnome.desktop.interface accent-color orange          # blue teal green yellow orange red pink purple slate
gsettings set org.gnome.desktop.interface enable-animations false      # no animations
```

For colors that follow your wallpaper, see [Matugen color scheme](matugen.md).
