# Windows x64 releases

d2r-client integrates the Windows x64 release. Tagged releases use GitHub Actions
([Windows x64 release](../.github/workflows/windows.yml)).

## Release workflow

This guide describes development requirements. For a published ZIP, use the matching
tag's inventory and checksum. Older tags can predate the versioned launchers and gateway.

[Windows x64 release](../.github/workflows/windows.yml) runs on version tag pushes and manual dispatch.
Both tag paths validate SemVer with an optional lowercase `v`, for example `v0.0.1`, `1.2.3` or
`v1.2.3-rc.1`. Only a protected tag push can run the GPU gate and publish.

### Unprotected tag pushes and client retries

To retry an existing public version, dispatch **Windows x64 release** on **main** with
`client_tag` set to the exact tag, for example `v0.0.1`. Leave the server inputs blank. A nonempty
`client_tag` selects only the hosted client job. Invalid tags and dispatches from other refs fail
before checkout. The job resolves the exact `refs/tags/` name, peels annotated tags and checks
the local tag and HEAD against that independent commit pin. For `v0.0.1` the pin must also equal
`2aa5baf366379268e9586af0364886dc120f016e`.

The retry runs `windows-pins.ps1` and `windows-build.ps1` from the dispatched main commit in
`runner/`. It leaves the tagged `d2r-client/` sources intact, including the DXC verifier. The
driver limits `PSModulePath` to the system Windows PowerShell modules during DXC verification
and restores it on success or failure. All signature and file checks still apply.

The read-only `client-components` job runs on GitHub-hosted `windows-2025` with public dependencies.
It uses no repository secrets, server inputs, self-hosted runner or test suite. It checks the tagged
commit, dependency pins, translator source and build inputs, then builds the client, launcher,
translator and, for tags with a gateway pin, the gateway. Before upload,
[windows-build.ps1](../tools/ci/windows-build.ps1) checks the exact file list, x64 headers, client stack, privacy, licence provenance, translator source archive,
launchers and pinned DXC runtime. A failure prevents upload.

The only output is the seven-day Actions artifact
`windows-x64-client-components-<clientsha>-<attempt>`. It contains the three EXEs under
`target/x86_64-pc-windows-msvc/release/`, `licence-stage/`, `runtime/` and an ungated `build.json`
with the run ID, attempt, version, source revisions and file hashes. For gateway-enabled tags,
`runtime/` includes the fourth executable, `d2-gateway.exe`, and `gateway-NOTICE.md`. A client-only
retry of a tag without `tools/ci/gateway.rev` uses that tag's older inventory and launchers.
For a retry, `client_tag` and `workflow_sha` identify the exact requested tag and the main driver.
The artifact name,
launcher revision and `revisions.d2r-client` use the tagged client commit. Retrieve the exact artifact by
ID from the reviewed run. Verify its digest, revisions and file hashes before local assembly.
Supply the reviewed server stage separately and run the complete local `sfab` gate on those exact
bytes before packaging. The client artifact alone cannot enter the automated gate or publish a release.

### Repository settings for protected tags and manual builds

- For automated releases, restrict creation, updates and deletion of release tags to trusted maintainers.
  Cover both workflow patterns, `v*` and `[0-9]*.[0-9]*.[0-9]*`. The version in the filename omits
  the prefix. A prerelease suffix marks a new GitHub release as a prerelease.
- For private checkouts and downloads, configure the Actions secret `D2_READ_TOKEN` with Contents read
  access to d2r-engine, d2-proto and d2-server. The build and gate jobs use read permissions. Only
  `publish` requests Contents write.
- Set all three Actions variables from **one reviewed, published d2-server release**.

| Variable | Required value |
| --- | --- |
| `D2_SERVER_REV` | Full 40-digit hexadecimal commit ID |
| `D2_SERVER_RELEASE_TAG` | Server tag resolving to that commit, matching `v[A-Za-z0-9][A-Za-z0-9.+-]*` |
| `D2_SERVER_RELEASE_SHA256` | 64 hexadecimal digits for the entire `d2-server-windows-x64.zip` asset |

The server release must also contain `d2-server-windows-x64.zip.sha256`. The build checks the tag's
commit, the checksum file and the downloaded ZIP against the pins, then verifies the extracted server
stage. It never builds d2-server.

After verifying the ZIP, the download step computes `server_members_sha256` over exactly 11 files.
Each ASCII row contains the lowercase SHA-256 of the raw file bytes, two spaces, the relative ZIP
path and a single LF. The digest covers the sorted rows, including those for `REVISION` and
`server-stage.json` without any text normalization. The workflow passes this digest to staging
and the gate as `SERVER_MEMBERS_SHA256` through Actions outputs, independently of the component
artifact. Both checks reject a mismatch before upload or execution, respectively.

**Manual dispatch with an empty `client_tag`** builds and retains ungated components only, even when dispatched on a tag.
Leave `server_rev`, `server_tag` and `server_sha256` blank to use the variables, or supply all three
for that run. Partial overrides fail. Dispatch cannot produce a gated ZIP or publish a release.

### Trusted gate runner

Restrict the `d2r-gate` environment to trusted release tags and the dedicated runner group to the
trusted release workflow. Keep pull requests and untrusted refs off this runner. The job selects
labels `self-hosted`, `Windows`, `X64`, `d2r-gate`. Provision
a Windows x64 desktop with a DX12 GPU, Git, 64-bit PowerShell and 64-bit Python 3.11 or newer on PATH.
Keep the game installation and gate inputs outside the job directory. Set these in the runner environment.
The first gate step masks runner paths and inputs before it reserves a fresh workspace. Keep runner
diagnostics private and use a private temporary directory on the workspace volume for packaging.

| Setting | Runner input |
| --- | --- |
| `D2R_GATE_HOST` | Reachable test realm DNS name or IPv4 address |
| `D2R_GATE_PROFILE` | Absolute path to the local gate profile for the test account and character |
| `D2R_GPU_RUN_PY` | Absolute path to the host's `gpu_run.py` GPU runner |
| `D2R_RELEASE_SAVES` | Absolute path to the generated `saves` directory below |
| `D2R_GAME` | Installed Diablo II: Resurrected directory if outside the default location |

The GPU runner is a host program outside this repository. It serializes GPU work on the host and
runs `gpu_run.py <job> --cap <seconds> --stop-env -- <command...>`. Keep it and every helper it loads
in one directory, and leave `D2R_GPU_LOCK_DIR` unset so it keeps its lock files next to itself.
List the reviewed files in the `d2r-gate` environment variable `D2R_GPU_HELPERS_SHA256` as
`sha256sum` lines (`<sha256>  <file name>`, lowercase hex, one per file, `gpu_run.py` included).
The CI wrapper checks each listed file in place before starting the gate. A missing or mismatched
file stops the job. The job never installs helpers or creates a separate lock. Update the list
together with a reviewed helper change.

Prepare the roster separately with a classic 1.14d installation, d2-proto's `d2hero` and a release
`d2-server`. Choose a new or empty output directory.

```text
python -I tools/ci/generate_roster.py --game <classic-dir> --hero <d2hero> --server <d2-server> --out <roster>
```

The generator checks the characters and equipment, compares saved stats with the server and requires
an exact round trip for every save before creating `<roster>/saves`. Point `D2R_RELEASE_SAVES` there.
The directory must contain exactly seven synthetic v96 level-99 softcore expansion saves, one per
class. The names are `StormQuiver.d2s`, `FrostEmber.d2s`, `BoneCaller.d2s`, `SunOath.d2s`,
`IronRoar.d2s`, `GaleClaw.d2s` and `DuskTalon.d2s`. Keep personal saves and generator reports out.
The gate and packager check names and bytes against the SHA-256 pins in
[`release_roster.py`](../scripts/release_roster.py) as well as validating headers and checksums.
The packager reads the files directly from `--saves DIR` and puts them under `1.14d-saves/`
beside the client executable. The `save_sha256` keys in `BUILD.json` and the sidecar include
that prefix. The gate checks the archived paths and bytes independently of `BUILD.json`.
Review recipe and pin changes together.

### From protected tag to download

1. **Build** on `windows-2025` checks out the tagged client and pinned engine, protocol, CASC reader
   translator and gateway. It builds the client with `world`, the launcher, translator and gateway for
   `x86_64-pc-windows-msvc` in release mode. It stages the server, runtime, launch scripts and licences
   with the binaries. **Before the first upload** on protected tag pushes and dispatch,
   [`component_inventory.py`](../tools/ci/component_inventory.py) checks the entire directory tree against
   the expected inventory, rejects links and unexpected files, validates stage metadata and licence
   paths, and checks runtime inputs. It scans all five executables and writes revisions and SHA-256
   hashes to `components/build.json`. A failure stops the upload.
2. **Gate** retrieves those components by artifact ID in a fresh job directory, checks them against
   clean checkouts and runs `release_gate.py run --skip-build --legs sfab`. Leg `s` tests the packaged
   server on loopback, including two games in one server process. Leg `f` exercises the realm front end.
   Legs `a` and `b` cover all five acts. The wrapper requires a passing verdict for the exact sources,
   executables and compiler. The packager runs `--check` on `Play.cmd` and both versioned Gateway
   presets in the extracted ZIP. The wrapper then verifies the ZIP inventory, hashes, manifest
   and `BUILD.json`. These offline checks do not exercise a live 3.4 realm.
3. **Publish** on `windows-2025` downloads the gated artifact by ID without checking out project code.
   It rechecks the checksum and tag target before creating the GitHub release with
   `d2r-client-<version>-windows-x64.zip` and its `.zip.sha256` file. It checks both published asset
   digests. A rerun verifies an existing release and fails on a draft or mismatched assets.

Both Actions artifacts have seven-day retention. Only the ZIP and checksum go to the GitHub release.
The licence checks verify the staged files and their provenance. Redistribution rights require separate review.

### Release path privacy

The hosted build uses Rust's `--remap-path-prefix` for release builds of the client, launcher,
translator and gateway, including target dependencies. This maps source, home, toolchain and build
paths to neutral prefixes. Other builders of release bytes must do the same. The server producer
must handle its own build paths.

The hosted checks scan every staged executable and the packager scans all five for literal home paths and
private IP addresses in UTF-8 and UTF-16LE. This targeted check cannot rule out every private value.
If it fails, fix the producing build or source, rebuild and gate the new bytes. Keep gated files intact.

### Windows runtime

The Windows client uses DirectX 12 only. The optional `vulkan` Cargo feature compiles development
code. It does not enable a Windows UI fallback. The release build leaves it off.

[`fetch_dxc.py`](../tools/ci/fetch_dxc.py) downloads Microsoft's pinned `dxc_2026_11_26.zip` (DXC `v1.10.2611`)
once during the hosted build. It checks the archive size and hash, member hashes, x64 architecture,
file version and Authenticode signature against the pinned Microsoft signer. The runtime gets one
compiler DLL, `dxcompiler.dll`, and three licence texts in `licenses/DXC/`. DXC validates DXIL internally.
The gate records the compiler hash and the package must match it. Neither stage ships `dxil.dll`.

### Launcher inventory

The development ZIP contains exactly these seven scripts from `tools/package/` at its root.
Preserve CRLF endings and the exact bytes from the selected client checkout.

| File | Purpose |
| --- | --- |
| `Play.cmd` | Defaults to 1.14d TCP/IP. Forwards explicit arguments to `d2r-realm.exe launch`. |
| `Play-1.14d-TCPIP.cmd` | Calls `Play.cmd --tcpip` for local v96 saves. |
| `Play-3.4-TCPIP.cmd` | Calls `Play.cmd --tcpip --d2r` for local v105 saves. |
| `Play-1.14d-MadWars-online.cmd` | Resolves the third-party realm address at launch and opens in-window sign-in. |
| `Play-1.14d-Gateway.cmd` | Runs `LocalRealm.ps1 -RealmProfile 1.14d` with classic archives. |
| `Play-3.4-Gateway.cmd` | Runs `LocalRealm.ps1 -RealmProfile 3.4` with active build 95032. |
| `LocalRealm.ps1` | Checks the package, manages loopback services and launches the selected private realm. |

The only option the five presets accept is `--check`. The launcher verifies the client
against the manifest, logs source revisions and verifies the listed server for TCP/IP and
`--check`. The Gateway presets additionally check the gateway, launcher and `Play.cmd` hashes.
`BUILD.json` uses `play_cmd_sha256` for `Play.cmd`, `launcher_sha256` for `d2r-realm.exe`
and `realm_presets` for the SHA-256 of each versioned preset and `LocalRealm.ps1`.
The packager compares the archived scripts byte for byte. Older unversioned presets stay
out of this inventory.

For 3.4 private play, select a matched client, launcher, gateway and game server. The helper
checks for gateway `--profile 3.4`, `--server-exe` and `--data-dir` support and server
`serve-realm --d2r`, `create-realm-character` and `inspect-realm-character` support at launch.
Preset `--check` skips installation and capability checks. Before promotion the packager
separately runs `LocalRealm.ps1 -RealmProfile 3.4 -Check -PackageCapabilities` on the verified
extraction. Both locked components must advertise these commands in local `--help` output.
This checks the CLI only. It needs no game installation and starts no realm services.
See the [play guide](native-play.md)
for service lifetime, local realm databases and the distinction between realm and offline saves.

## Source revisions

A build of d2r-client consists of these sources:

- the client HEAD;
- d2r-engine and d2-proto at the HEADs of the sibling checkouts patched in `.cargo/config.toml`;
- `casc-reader-rs`, patched by path in the client but pinned only by d2r-engine: at the engine's pin;
- the fork commits of the Cargo.lock files involved;
- `dxbc-shader-translator` at the commit pinned in `translator-source.toml` (see below).

Local tools refuse a patched sibling whose HEAD differs from the consumer's pin. The exception is a difference
that touches only files outside the build inputs (documentation and the sibling's own `.cargo/`): such a
HEAD counts as pin-equivalent. Actions requires the exact pinned commits.

These revisions are recorded in several places:

- `d2r-realm.manifest`, as `source <name> <sha>` and `source fork/<name> <sha>` lines. The launcher
  prints them after `Client revision` and writes them to its session log (`%LOCALAPPDATA%\d2r-client\logs`; formerly
  `%LOCALAPPDATA%\D2RVS\logs`, where the older logs stay).
- The package's `BUILD.json`, in `sources` and `source_pins`.
- The packager's local JSON sidecar (`sources`) and the release-gate verdict (`sources`).

`package_playtest.py` refuses a gate verdict that names other sources. It also refuses an external build
(`<target-dir>/../build.json`) whose revisions differ from the layout.

### Shader translator source

`dxbc-shader-translator.exe` is a separate GPL-3.0 program (it links iridia). The shipped copy is built from the
public repository https://github.com/5andr0/dxbc-shader-translator at the commit in `translator-source.toml`
(`[translator] rev`, with the engine revision it was exported from in `engine_rev`). The layout checks out that
commit as `dxbc-shader-translator/`; `d2layout.sources()` refuses another HEAD or a dirty tree and records it as
`source dxbc-shader-translator <sha>` (the launcher prints `Source dxbc-shader-translator <sha>`). Actions
(`windows-build.ps1`) builds the translator in that workspace.
The gate uses the staged executable with `--skip-build`.
`package_licences.py` puts that exact commit (the whole tree, `git archive`) plus the git crates it links into
`licenses/dxbc-shader-translator/dxbc-shader-translator-source.zip` and names the repository URL and commit in
`GPL-SOURCE.txt`. Client revisions without the pin file built the translator in d2r-engine.

The engine still holds the translator crates (d2r-engine `crates/d2r-shader*`, `tools/iridia-terrain`).
`tools/translator_source.py` keeps the two in step:

- `translator_source.py export --engine <dir> --engine-rev <rev> --public <dir> [--depinfo <file>]`: writes the translator closure of an engine
  revision into the public checkout (package Cargo.toml files get the public licence lines and no default
  features; every other file byte for byte) and its `SOURCE.json` (engine revision, git tree per package);
- `translator_source.py check`: compares the engine pin of the client with the public pin and fails when a
  translator file, a fork pin or the `rust-toolchain.toml` channel differs. It is fatal: `package_playtest.py` refuses
  the package;
- `translator_source.py match --engine-rev <rev>`: the newest pushed public commit (`origin/main`) that is the
  translator source of an engine revision. Move `translator-source.toml` to it together with the engine
  pin; without a pushed commit there is no pin;
- `translator_source.py audit --public <dir> [--since <rev>] [--rules <file>]` checks HEAD and the trees,
  messages and identities of commits since the selected revision. The default covers all reachable
  history. Findings, missing rules and invalid rules block publication with exit code 1.
- `translator_source.py pin`: prints the `translator-source.toml` pin.

Provide an **untracked** UTF-8 TOML rules file at `d2r-client/.workspace/translator-audit.toml`
or pass its path with `--rules`. Its only key, `terms`, must be a nonempty array of nonblank,
single-line strings without surrounding whitespace. Include private host names, account names,
home paths and email identifiers locally. Matching ignores case and treats runs of either path
separator alike. Keep the rules outside the public tree and out of artifacts.

To publish the translator, export and review the diff, then commit locally with a noreply identity
and no AI attribution. The audit reads Git objects, so run it on the committed candidate before
fast-forwarding `main` and pushing. Pin an exact Rust release in `rust-toolchain.toml`. Once the
audit passes and the commit is pushed, update `translator-source.toml` to that commit with the engine
pin, then run `check`.

### Game server (d2-server.exe)

The server stage contains `d2-server.exe`, `REVISION`, `server-stage.json` and `licenses/d2-server/`.
Actions obtains it from the [pinned server release](#repository-settings-for-protected-tags-and-manual-builds). For a local playtest,
`package_server.py fetch` collects the current server build of a build host with its licence files and
verifies the download (`--vps`, `D2_BUILD_HOST`). Pass `--rev` to require a specific commit. The option checks the build already available
on the server. It cannot select an older build.

The gate and packager both default to `<target-dir>/../d2-server-stage` and accept `--server-stage`
and `--server-rev`. Keep that stage unchanged through packaging. The packager checks its files and
requires leg `s` to have passed on the same server revision and executable digest. The ZIP puts
`d2-server.exe` next to `d2r-client.exe` for local hosting. The launcher manifest records the server
SHA-256 and the revisions of d2-server and its own d2-proto and casc-reader-rs dependencies.
`BUILD.json` and the local sidecar record them under `d2_server`.

### Gateway inputs

[windows-pins.ps1](../tools/ci/windows-pins.ps1) reads [gateway.rev](../tools/ci/gateway.rev) as one full
commit ID (40 lowercase hexadecimal digits) followed by LF. Actions checks out that revision of `d2-gateway`,
builds the x64 executable and stages it with the source `NOTICE.md` renamed to
`gateway-NOTICE.md`. The build passes the executable's SHA-256 separately to the gate
as `GATEWAY_SHA256`. Compare it with `sha256["runtime/d2-gateway.exe"]` and check
`revisions["d2-gateway"]` in the component `build.json`.

For local assembly, supply both files from a trusted build of the pin. Use the reviewed
build's executable digest for `--gateway-sha256` (64 lowercase hex digits) and the full
commit for `--gateway-rev`. Keep both values unchanged through the gate and packaging.
The executable digest is separate from the server ZIP checksum and the notice digest.

- [release_gateway.py](../scripts/release_gateway.py) checks the revision against the script
  checkout and selected client worktree, the executable against the supplied hash and the
  notice against `NOTICE_SHA256`. It also checks file types, x64 PE32+ headers and privacy.
  A changed notice needs a separate review.
- `release_gate.py run` and `package_playtest.py` require both pins. They also check recorded
  gateway inputs in component builds. The gate records `gateway_rev` and `gateway_sha256` in
  the verdict. The packager requires both to match. Pass both flags to `release_gate.py check`
  to compare an existing verdict.
- The launcher logs the manifest entry `source d2-gateway <rev>`. `BUILD.json` and the local sidecar record
  `gateway_rev`, `gateway_sha256`, `gateway_source` and `gateway_license`. The ZIP includes
  `d2-gateway.exe` and `gateway-NOTICE.md` at its root. Keep realm databases out of the package.
