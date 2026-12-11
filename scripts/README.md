# Release packaging scripts

Prepare distributable CAE artifacts. **They prepare, never publish** — no
`cargo publish`, no `npm publish`, no git tag, no release creation.
Publication requires explicit project authorization (a standing project
rule).

| Script | Platform | Output |
|---|---|---|
| `release.ps1` / `release.sh` | Windows / Linux / macOS | one-command release: version refresh + tests + package, then SEMVER verification (see below) |
| `package.ps1` | Windows | `dist/cae-<version>-<platform>/` + `.zip` + `.sha256` |
| `package.sh` | Linux / macOS | `dist/cae-<version>-<platform>/` + `.tar.gz` + `.sha256` |

## Usage

```sh
# Windows — build a release (tests on by default)
pwsh scripts/release.ps1
pwsh scripts/release.ps1 -SkipTests     # skip the test suites (not recommended)
pwsh scripts/release.ps1 -SkipBuild     # reuse the existing release binary

# Linux / macOS
scripts/release.sh
scripts/release.sh --skip-tests
scripts/release.sh --skip-build

# Windows — packaging only
pwsh scripts/package.ps1                # build + bundle
pwsh scripts/package.ps1 -WithTests     # run all test suites first (recommended)
pwsh scripts/package.ps1 -SkipBuild     # reuse the existing release binary

# Linux / macOS — packaging only
scripts/package.sh
scripts/package.sh --with-tests
scripts/package.sh --skip-build
```

The `release` scripts delegate to the `package` scripts and then enforce
the SEMVER requirement on the finished release: the artifact name, the
`VERSION` file inside the package, `RELEASE-NOTES.txt` and the packaged
binary must all carry the project version (`YYYY.M.D+build-<N>`; the
binary reports the date part, since cargo cannot carry build metadata).
A failed check aborts with a `PROBLEM:` list.

Both scripts resolve the repository root from their own location, refresh
the project version first (see "Project versioning" below — every packaging
run bumps the build number), read the full version from the `VERSION` file
and the plugin version from `plugins/opencode/package.json`, and replace any
previous package/archive for the same version+platform.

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
├── images/              README logo asset (the packaged README links it —
│                        kept so the README renders intact offline)
├── scripts/
│   └── README.md        this file (packaging / versioning / installer docs)
├── install.ps1          Windows one-step installer (cae binary + the
│                        OpenCode plugin, installed GLOBALLY)
├── install.sh           Linux/macOS one-step installer
├── README.md
├── VERSION              the full project version (YYYY.M.D+build-<N>)
└── RELEASE-NOTES.txt    version, commit, build time, binary SHA256,
                         quick start, the NOT-PUBLISHED status line
```

## The installers

`install.ps1` / `install.sh` (shipped at the package root) give a
downloaded package a one-command install:

- copy the `cae` binary to an install directory (Windows default
  `%LOCALAPPDATA%\cae\bin`, Linux/macOS default `~/.local/bin`; override
  with `-InstallDir` / `--install-dir`) and add it to the user PATH.
  Restart the shell afterwards (on Windows, the terminal app may also need
  restarting). On Linux/macOS, bash, zsh, fish and sh startup files are
  supported; other shells need manual PATH configuration.
- install the OpenCode plugin **GLOBALLY** — into the OpenCode config
  directory's `plugins/` folder (`~/.config/opencode/plugins/cae`,
  `$XDG_CONFIG_HOME` honored) — so it is active for every project, and run
  `npm install` there (Node.js >= 20 checked; `-SkipPlugin` /
  `--skip-plugin` for a binary-only install)

Global-only is deliberate: one install, every project; the controller
stays per-project and the plugin is idle where no `.cae/` exists. An
existing global plugin directory is replaced (re-run the installer to
update). The installers update PATH configuration but never modify existing
OpenCode configuration and never publish anything.

Installer PATH checks, from a source checkout (tests are not shipped in the
package). The Windows check uses a built release binary and intercepts
user-PATH access rather than changing the real environment:

```text
pwsh scripts/tests/install-path.ps1
bash scripts/tests/install-path.sh
```

## Project versioning

The project version is calendar-versioned semver, recorded in the `VERSION`
file at the repository root:

```text
YYYY.M.D+build-<N>
```

- `YYYY.M.D` is the UTC date, month and day NOT zero-padded (so the date
  part stays valid semver, e.g. `2026.6.5`).
- `<N>` is a monotonically increasing build number, bumped on every refresh.
- The date part is also the crate/package version: `Cargo.toml`
  (`[workspace.package]`), `Cargo.lock` and the plugin's
  `package.json`/lockfile carry `YYYY.M.D` (crates.io does not accept build
  metadata, so the publishable version is the date part).

`scripts/update-version.ps1` / `update-version.sh` refresh the version:
they bump the build number, write `VERSION`, and sync the date part into
`Cargo.toml`, `Cargo.lock` and the plugin package (via `npm version`).
The packaging scripts call them on every build; run them manually any time.

Every working copy should also install the pre-commit hook so each
check-in refreshes the version and commits it:

```sh
# Windows
pwsh scripts/install-hooks.ps1
# Linux / macOS
scripts/install-hooks.sh
```

The hook runs `update-version.sh` and stages `VERSION`, `Cargo.toml`,
`Cargo.lock` and the plugin package files into the commit. Git hooks are
per-clone and are not transferred by clone — run the installer once per
working copy. (`git commit --no-verify` skips it.)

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