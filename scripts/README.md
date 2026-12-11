# Release packaging scripts

Prepare distributable CAE artifacts. **They prepare, never publish** — no
`cargo publish`, no `npm publish`, no git tag, no release creation.
Publication requires explicit project authorization (a standing project
rule).

| Script | Platform | Output |
|---|---|---|
| `package.ps1` | Windows | `dist/cae-<version>-<platform>/` + `.zip` + `.sha256` |
| `package.sh` | Linux / macOS | `dist/cae-<version>-<platform>/` + `.tar.gz` + `.sha256` |

## Usage

```sh
# Windows
pwsh scripts/package.ps1                # build + bundle
pwsh scripts/package.ps1 -WithTests     # run all test suites first (recommended)
pwsh scripts/package.ps1 -SkipBuild     # reuse the existing release binary

# Linux / macOS
scripts/package.sh
scripts/package.sh --with-tests
scripts/package.sh --skip-build
```

Both scripts resolve the repository root from their own location, read the
version from `Cargo.toml` (`[workspace.package]`) and the plugin version
from `plugins/opencode/package.json`, and are idempotent (they replace a
previous package/archive for the same version+platform).

## What goes into the package

```text
cae-<version>-<platform>/
├── bin/cae(.exe)        release binary (strip + lto per Cargo.toml)
├── opencode-plugin/     OpenCode plugin SOURCE bundle (src, tests,
│                        package.json, package-lock.json, tsconfig.json,
│                        README.md) — node_modules deliberately excluded;
│                        the installer runs `npm install` there
├── templates/           distributable project templates (AGENTS/CAE/TASKS/
│                        PROGRESS + README)
├── specification/       protocol.md, commands.md, states.md,
│                        client-interface.md
├── docs/                user guides + integration notes
├── README.md
└── RELEASE-NOTES.txt    version, commit, build time, binary SHA256,
                         quick start, the NOT-PUBLISHED status line
```

## Why the plugin ships as source

The plugin's only runtime dependency is `@opencode/plugin`, and OpenCode
loads the plugin's TypeScript directly (no build step). Bundling
`node_modules` would bake in a platform-specific tree; shipping source +
lockfile lets the target machine resolve its own dependencies with
`npm install` (requirements: Node.js >= 20; OpenCode >= 2.x).

## Before packaging

Run the suites and make them green (or pass `-WithTests` / `--with-tests`):

```sh
cargo test --workspace          # Rust: core + protocol + cli
# plugins/opencode: npm run typecheck && npm test   (Node >= 23.6)
```

`dist/` is git-ignored; artifacts stay local until (if ever) an authorized
publication step exists.