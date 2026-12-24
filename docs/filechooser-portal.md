# Bennu 文件选择后端

Bennu 自带 xdg-desktop-portal 的 FileChooser 后端：同一个程序 `bennu` 带
`--file-chooser-service` 起的另一个进程，主窗口关了、崩了都不影响它。接管系统
文件选择框后，浏览器、Flatpak 应用等走 portal 协议的软件弹出"选文件 /
另存为"时显示的是 Bennu 的选择窗口。

## 支持范围

- `OpenFile`：单选/多选（`multiple`）、选文件夹（`directory`）、文件类型
  过滤（`filters` / `current_filter`）、自定义确认文案（`accept_label`）、
  `choices` 选项（下拉/复选）、响应回传 `choices` 与 `current_filter`
- `SaveFile`：默认文件名（`current_name`）、覆盖二次确认、按激活过滤
  规则自动补全扩展名（确认瞬间补全：输入“照片”+ `*.png` 过滤 →
  存为 `照片.png`；已带扩展名或无匹配 glob 则保持不变）、`choices`、
  响应回传 `choices` 与 `current_filter`
- `SaveFiles`：批量另存（`current_names` 文件名列表只读展示，用户只选
  目标目录，确认返回 `目录/每个名字` 的完整路径列表）；目标目录存在
  同名文件时二次覆盖确认；列表为空或回收站视图下禁用确认
- `choices`（三种模式）：非空选项列表渲染下拉框，空选项列表（协议的
  boolean 形态）渲染复选框；确认响应的 `choices` 键回传全部
  `(id, 选中值)`
- `current_filter`：调用方传了 `filters` 时，响应携带 `(sa(us))` 形态的
  `current_filter`（确认时激活的规则）；未传则不带该键
- 起始目录优先级：调用方 `current_folder` > 上次记忆（`~/.config/bennu/portal.toml`）
  > Home

## 手动接管（安装后不会自动生效）

安装包只注册后端声明，不改变系统默认。配置文件按桌面环境命名，
放在 `~/.config/xdg-desktop-portal/`（用户级，覆盖发行版同名文件）：

| 桌面环境 | 配置文件名 |
|---|---|
| GNOME | `gnome-portals.conf` |
| KDE Plasma | `kde-portals.conf` |
| Hyprland / Sway / niri | `hyprland-portals.conf` / `sway-portals.conf` / `niri-portals.conf` |
| Xfce / MATE / LXQt / Budgie / COSMIC | `xfce-portals.conf` 等同名规则 |
| 其他 / 未知（i3、Openbox 等） | `portals.conf` |

内容统一（推荐只接管文件选择，`default` 保持系统原有回退链）：

    [preferred]
    org.freedesktop.impl.portal.FileChooser=bennu;

注意：

- `$XDG_CURRENT_DESKTOP` 决定读取哪个文件名；同名键重复时取最后一行。
- 改完重启 xdg-desktop-portal：`systemctl --user restart xdg-desktop-portal`。
- 需要 xdg-desktop-portal ≥ 1.17（`portals.conf` 机制；更老版本只认
  `.portal` 的 `UseIn` 字段，本后端故意不写）。

## 应用侧是否走 portal（与桌面环境无关）

- Flatpak / Snap 应用：强制走 portal，零配置生效。
- Firefox：非沙箱默认不走；`about:config` 设
  `widget.use-xdg-desktop-portal.file-picker = 1`，或以 `GTK_USE_PORTAL=1`
  启动。
- Chromium / Electron：Wayland 下默认走；X11 需手动开启对应 flag。
- 原生 GTK 应用：设 `GTK_USE_PORTAL=1` 强制走（影响全部 GTK 对话框）。
- Qt 应用：非 Flatpak 默认不走 portal（Qt 6.6+ 才有 portal 对话框）。

## 回退

删除或注释掉 portals.conf 中的 bennu 行，再重启 xdg-desktop-portal，
系统自动回退到默认后端（如 xdg-desktop-portal-gtk）。

## 常驻生命周期

文件选择服务常驻运行：首次拉起后不再空闲自退，后续唤出直接复用进程，
避免每次冷启动约 2 秒的首帧延迟（代价是约 20MB 常驻内存，与
xdg-desktop-portal-gtk 的常驻形态一致）。

### 安装包版

- 安装包提供 systemd user unit `bennu-portal.service`
  （`/usr/lib/systemd/user/`，`Type=dbus`），随图形会话启停
  （`PartOf=graphical-session.target`）。
- D-Bus service 文件中的 `SystemdService=bennu-portal.service` 把
  activation 交给 systemd 托管：首次文件选择请求拉起 unit，之后常驻到
  会话结束。

### 开发环境（scripts/install-bennu-dev.sh）

脚本安装 dev 专用 unit `bennu-portal-dev.service`（命名对齐
`bennu-search-dev.service` 惯例，避免遮蔽系统安装包的同名 unit）：

- `ExecStart` 是脚本装进开发目录的 `bennu` 加 `--file-chooser-service`，和主程序一起换新；
- 用户级 D-Bus service 文件
  （`~/.local/share/dbus-1/services/org.freedesktop.impl.portal.desktop.bennu.service`）
  由脚本幂等维护 `SystemdService=bennu-portal-dev.service` 一行，
  已有手写内容（如自定义 `Exec=`）保持不变；
- `systemctl --user enable` 挂到 `graphical-session.target`，登录自启。

窗口用 CPU 画，只有预览里放着视频的窗口用显卡画：用哪块卡、能不能用，和主窗口一样按启动时试出来的记录走
（设置 › 渲染显卡），没试通就一直用 CPU。

### 升级流程

二进制更新后必须重启服务，否则旧进程继续用旧代码服务请求：

    # 开发环境：构建后重跑安装脚本，它会重启服务
    scripts/install-bennu-dev.sh --yes

    # 安装包版：deb/rpm/AUR 升级后
    systemctl --user daemon-reload
    systemctl --user restart bennu-portal

0.6.2-rc.7 和更早的安装包里它是单独的程序 `/usr/bin/bennu-portal`，之后并进了 `bennu`。从那些版本升上来，
少了 `daemon-reload` 会按旧的路径起、起不来；注销再登录也行。

### 排障

- 查日志：`journalctl --user -u bennu-portal`（开发环境 unit 名为
  `bennu-portal-dev`）。
- bus 名 `org.freedesktop.impl.portal.desktop.bennu` 被残留进程占用导致
  新进程起不来：先 `systemctl --user stop bennu-portal`，再手动前台运行
  `/usr/bin/bennu --file-chooser-service`（开发环境为 `~/.local/share/bennu-dev/prefix/bin/bennu`）
  定位原因。

## 验证

直接调用后端 D-Bus 服务（不经 xdg-desktop-portal 主进程），调用会
阻塞到窗口操作完成，直接返回 `(response, results)`：

    gdbus call --session \
        --dest org.freedesktop.impl.portal.desktop.bennu \
        --object-path /org/freedesktop/portal/desktop \
        --method org.freedesktop.impl.portal.FileChooser.OpenFile \
        "/org/freedesktop/portal/desktop/request/<sender>/<token>" \
        "" "" "标题" {}
