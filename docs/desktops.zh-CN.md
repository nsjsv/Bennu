# 在各家桌面上用

[English](desktops.md)

装好就生效的，和要自己加一两行配置的，按桌面列在下面。

- [所有桌面](#所有桌面)
- [KDE Plasma](#kde-plasma)
- [GNOME](#gnome)
- [niri、sway、Hyprland](#niriswayhyprland)

## 所有桌面

### 深浅色、强调色、动画

- **深浅色**：默认跟系统，系统切换时所有窗口立刻跟着变。
- **强调色**：在「设置 → 外观」的配色里选「系统强调色」，就用系统里选的那个颜色，换了也立刻跟着变。
- **动画**：系统里关了动画，Bennu 也关。

### 设为默认文件管理器

```bash
xdg-mime default bennu.desktop inode/directory
```

浏览器、下载工具的「在文件夹中显示」走的是另一条路：系统里谁登记了 `org.freedesktop.FileManager1` 就叫谁。Bennu 开着时会接；想让它没开着时也由 Bennu 来接，建一个文件 `~/.local/share/dbus-1/services/org.freedesktop.FileManager1.service`：

```ini
[D-BUS Service]
Name=org.freedesktop.FileManager1
Exec=/usr/bin/bennu --activation-service
```

重新登录后生效。放在自己的文件夹里的优先于系统里别的文件管理器装的那份；删掉这个文件就改回去。

### 快捷键能绑的命令

| 命令 | 做什么 |
|---|---|
| `bennu --toggle` | 窗口在前面就关掉，否则叫到前面，没开就启动 |
| `bennu --show` / `bennu --hide` | 只叫出来 / 只关掉 |
| `bennu --box` | 打开[超级输入框](super-box.md) |
| `bennu --search 发票` | 打开窗口，在所有已索引位置里搜这几个字 |

### 文件选择窗口

让浏览器、Flatpak 应用的「打开 / 另存为」也用 Bennu 的窗口，见[文件选择框](filechooser-portal.md)。

## KDE Plasma

- **搜索**：KRunner 和应用菜单里直接搜得到 Bennu 索引的文件，按名字和内容都行。每条结果旁边有「在文件夹中显示」。不想要的话在 KRunner 的设置里关掉 Bennu。
- **任务栏**：复制、移动、压缩这些活超过半秒，图标上就显示进度。右键图标有「新窗口」。
- **剪切和复制**：和 Dolphin 互相剪切粘贴，两边都是移动。

## GNOME

- **搜索**：在概览里打字，直接列出 Bennu 索引的文件。点结果左边的 Bennu 图标，在 Bennu 里接着搜。顺序和开关在「设置 → 搜索」。
- **程序坞**：装了 Dash to Dock 或 Ubuntu Dock 时，图标上显示进度。GNOME 自带的那条不显示进度。

## niri、sway、Hyprland

### 快捷键

按一下叫出来，再按一下收起来。

niri（`~/.config/niri/config.kdl`）：

```kdl
binds {
    Mod+E { spawn "bennu" "--toggle"; }
    Mod+Alt+Space { spawn "bennu" "--box"; }
}
```

sway（`~/.config/sway/config`）：

```
bindsym $mod+e exec bennu --toggle
bindsym $mod+Mod1+space exec bennu --box
focus_on_window_activation focus
```

Hyprland（`~/.config/hypr/hyprland.lua`）：

```lua
hl.bind("SUPER + E", hl.dsp.exec_cmd("bennu --toggle"))
hl.bind("SUPER + ALT + Space", hl.dsp.exec_cmd("bennu --box"))
hl.config({ misc = { focus_on_activate = true } })
```

sway 和 Hyprland 的最后一行不能少：它们默认不许已经开着的窗口跳到前面，只给它标一个提醒。

### niri 上窗口发蓝

niri 的焦点框默认是垫在窗口底下的一整块颜色，Bennu 的窗口半透明，颜色会透上来。加一条规则，只画边上那一圈：

```kdl
window-rule {
    match app-id="^bennu$"
    draw-border-with-background false
}
```

### 深浅色和强调色

装上 `xdg-desktop-portal-gtk`，再用 `gsettings` 改，GTK 程序和 Bennu 一起变：

```bash
gsettings set org.gnome.desktop.interface color-scheme prefer-dark     # 浅色是 default
gsettings set org.gnome.desktop.interface accent-color orange          # blue teal green yellow orange red pink purple slate
gsettings set org.gnome.desktop.interface enable-animations false      # 关动画
```

想让颜色跟着壁纸走，见 [Matugen 配色](matugen.md)。
