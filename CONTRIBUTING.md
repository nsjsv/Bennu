# Contributing to Bennu

English | [简体中文](CONTRIBUTING.zh-CN.md)

## Reporting problems and sharing ideas

- Something broken, slow or drawn wrong: open an [Issue](https://github.com/nsjsv/Bennu/issues), one problem per issue. Please search the existing ones first.
- Usage questions, ideas and chat: join the [group](https://t.me/bennu_chat).

## Before writing code

- Bug fixes, typos and translations: open a PR directly.
- New features, or changes to how something works today: open an issue first and wait until it is agreed on, so your work isn't wasted.

## Branches

| Branch | Purpose |
| - | - |
| `main` | Always the latest. Every PR goes here |
| `release/X.Y.Z` | Cut once the first preview is out. Bug fixes only; previews and the stable version are released from it |
| `stable`, `preview` | Updates for NixOS users, moved automatically on release. Don't target them |

Fixes for bugs in a preview go to `main` too. The maintainer decides which ones to carry over to the version being tested.

## Changing code

See the [README](README.md#building-from-source) for dependencies and build steps. Before opening a PR, check the crates you changed:

```bash
cargo clippy -p <crate>
cargo test -p <crate>
```

Warnings that were already there are fine; just don't add new ones.

- One PR does one thing. Leave unrelated code alone.
- Don't run `cargo fmt` on a whole crate: some older files were never formatted, and it would add many unrelated changes. Format only the lines you touched.
- Fix the root cause of a bug, and add a test that catches it.
- Show errors to the user or pass them up; never swallow them. Take extra care with code that touches files: stopping with an error is always better than losing a file.
- Text in the interface needs both English and Chinese, in `crates/bennu-localization/src/catalog/`.
- If you add a dependency, explain why in the PR.

In the PR, say what changed, why, and how you tested it (distribution and desktop environment). Add a screenshot if the interface changes.

## Commit messages

Write them in English, following [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/), with a first line of at most 72 characters:

```text
fix(desktop-linux): show shares mounted under /srv
```

Common types: `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, `chore`. The scope is the crate you changed; leave it out when there are several.

## Code written with AI

AI is welcome, as long as you say so. If the code in your PR is mostly generated or heavily modified by AI, start the title with `[AI]`:

```text
[AI] Fix file search refresh issue
```

No tag is needed if AI only helped with research, wording or troubleshooting.

With or without AI, understand and run your change before submitting it.

## License

Contributions are released under the project's license, [GPL-3.0-or-later](LICENSE).
