# Niri 悬浮窗口配置

Bennu 的设置、属性、预览、LocalSend 和发送到手机都是主窗口的子窗口。[Niri](https://github.com/YaLTeR/niri)
默认就让有父窗口的窗口悬浮打开、摆在父窗口旁边，不需要额外配置。

## 文件选择器

文件选择器（portal 进程）的父窗口在调用它的那个程序里，Niri 目前没有把它挂过去的协议（xdg-foreign），
所以它默认会平铺。想让它悬浮，在 `~/.config/niri/config.kdl` 中与已有的 `window-rule` 并列加入：

```kdl
window-rule {
    match app-id="bennu-filechooser"
    open-floating true
}
```

保存后 Niri 会自动重载配置。

## 用快捷键呼出和收起

`bennu --toggle` 在窗口在前台时关掉它，否则呼出到前面（没开就启动）。关窗口和点关闭键一样：没有任务就退出进程，
还有复制之类的任务就留在后台做完。热启动很快，不需要常驻。绑定例子：

```kdl
binds {
    Mod+E { spawn "bennu" "--toggle"; }
}
```

只想呼出用 `--show`，只想关掉用 `--hide`。

## 窗口 app-id

| 窗口 | app-id |
| --- | --- |
| 主窗口 | `bennu` |
| 设置 | `bennu-settings` |
| 属性 | `bennu-properties` |
| 预览 | `bennu-preview` |
| 发送到手机 | `bennu-transfer` |
| LocalSend | `bennu-localsend` |
| 文件选择器（portal 进程） | `bennu-filechooser` |

## 说明

- 旧版本需要给 `bennu-settings` 等窗口加 `open-floating` 规则；现在不需要了，留着也没有影响；
- 规则在窗口打开时应用：已打开的窗口不受影响，关掉重开即可按规则浮动；
- 可以用 `niri msg windows` 查看当前各窗口的 app-id，用于确认规则是否匹配。
