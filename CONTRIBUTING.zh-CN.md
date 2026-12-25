# 参与 Bennu

[English](CONTRIBUTING.md) | 简体中文

## 报问题、提想法

- 出错、卡顿、显示不对：提 [Issue](https://github.com/nsjsv/Bennu/issues)，一个 Issue 只说一件事。先搜一下有没有人报过。
- 怎么用、想法、闲聊：到[群里](https://t.me/bennu_chat)说。

## 写代码之前

- 修 bug、改错字、补翻译：直接提 PR。
- 新功能，或者会改变现有用法的：先开 Issue 说一声，定了再写，免得白写。

## 分支

| 分支 | 用途 |
| - | - |
| `main` | 永远最新。所有 PR 都提到这里 |
| `release/X.Y.Z` | 发第一个测试版以后切出来，只修 bug，测试版和正式版从这里发 |
| `stable`、`preview` | 给 NixOS 用户更新用，发版时自动挪，不要往这里提 |

测试版里的 bug 也提到 `main`，要不要放进正在测试的版本由维护者来搬。

## 改代码

依赖和编译方法见 [README](README.zh-CN.md#从源码构建)。提 PR 之前，把改到的 crate 跑一遍：

```bash
cargo clippy -p <crate>
cargo test -p <crate>
```

原来就有的警告不用管，别多出新的就行。

- 一个 PR 只做一件事，不顺手改别处。
- 不要对整个 crate 跑 `cargo fmt`：有些旧文件没有格式化过，会带出一堆无关的改动。只整理自己改的那几行。
- 修 bug 时找到根上的原因再改，并加一个能抓住它的测试。
- 出错了要让用户看到或者往上传，不要悄悄吞掉。会动文件的代码尤其要小心：宁可停下报错，也不能丢文件。
- 界面上的文字中英文都要有，写在 `crates/bennu-localization/src/catalog/`。
- 要加新的依赖，在 PR 里说明为什么。

PR 里写清楚：改了什么、为什么、怎么测的（发行版、桌面环境）。界面有变化的附一张截图。

## 提交信息

用英文，照 [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) 写，第一行不超过 72 个字符：

```text
fix(desktop-linux): show shares mounted under /srv
```

常用的类型：`feat`、`fix`、`perf`、`refactor`、`docs`、`test`、`build`、`ci`、`chore`。括号里是改到的 crate，跨好几个就不写。

## 用 AI 写的代码

可以用 AI，但要标明。代码主要由 AI 生成，或者经过 AI 大量修改的，在 PR 标题前加上 `[AI]`：

```text
[AI] 修复文件搜索刷新问题
```

只用 AI 查资料、解释代码、帮忙排查的，不用标。

不管用没用 AI，提交前自己都要看懂、跑过。

## 许可证

提交的代码按本项目的 [GPL-3.0-or-later](LICENSE) 发布。
