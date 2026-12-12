# Contributing to Ailfred

Ailfred is a personal project. Issues are welcome: bug reports, feature requests and questions.
Pull requests from outside are not accepted (the repository only lets collaborators open them).
If you have a fix in mind, describe it in an issue, with the code if it helps, and it can land
from there.

## Filing an issue

- **A bug?** Use the bug report form. Include the smallest steps that show it, the version line
  from the bottom of Settings (`Ailfred 0.1.0 (build …)`, or `development build` for
  `cargo run`) or the commit (`git rev-parse --short HEAD`), your macOS version and Mac, and
  which model you were using (Claude with an API key, Claude Code, pi, or the mock model). The
  installed app writes its log to `~/Library/Logs/Ailfred.log` (a `cargo run` build prints it in
  the terminal); the lines around the problem often say more than a description. Leave out API keys, tokens and private conversation text.
- **Something you'd like Ailfred to do?** Use the feature request form, and say what you were
  trying to get done and where Ailfred got in the way.
- **A bug in Rune itself?** If it reproduces in [Rune](https://github.com/anomalyco/rune)
  without Ailfred, report it there with a minimal repro.
- **A security problem?** Never in a public issue: see [SECURITY.md](SECURITY.md).

## Building it locally

You need macOS 14 or later, [rustup](https://rustup.rs) (the toolchain is pinned in
`rust-toolchain.toml` and installs itself), Node.js with npm, Python 3, and a checkout of Rune
beside this repository as `../_references/rune`. [docs/install.md](docs/install.md) has the
folder layout, the Rune commit Ailfred was last checked with, and what to do when Rune's patches
change.

```sh
cargo run                      # a development build (settings under com.ailfred.dev)
AILFRED_MOCK_MODEL=1 cargo run # with a mock model instead of Claude or pi
scripts/check                  # build, clippy, tests, web page checks
scripts/check <filter>         # only the tests whose names match
```

`scripts/check` stops at the first failing step:

| Step | What it runs |
| --- | --- |
| build | `cargo build --workspace --all-targets` |
| clippy | `cargo clippy --workspace --all-targets -- -D warnings` |
| test | `cargo test --workspace`, with settings in a scratch folder |
| web | `npm --prefix web run check`: type check, tests and build of the web view's page (`npm ci --ignore-scripts` first if `web/node_modules` is missing) |

There is no CI, so `scripts/check` is the gate. `git config core.hooksPath scripts/hooks` runs
it before every push. The protocol's fixtures are rewritten after a deliberate change with
`UPDATE_FIXTURES=1 cargo test -p ailfred-protocol`.

## Conventions

The repo's conventions (module layout, test names as sentences, test-first, commit and branch
names) are in [CLAUDE.md](CLAUDE.md); it is written for coding agents but explains how the code
is laid out for anyone reading it. The words used in the code and the UI are in
[CONTEXT.md](CONTEXT.md).

## License

Ailfred is [MIT](LICENSE) licensed.
