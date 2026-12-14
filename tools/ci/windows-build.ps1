# Run from GITHUB_WORKSPACE on a fresh hosted runner. Keep the Cargo trees,
# launcher inputs and executable directories separate until the release gate.
#Requires -Version 7.4
param([switch] $ClientOnly)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_OS -ne 'Windows' -or $env:RUNNER_ARCH -ne 'X64') {
    throw 'This build requires Windows x64 on GitHub Actions'
}

& "$PSScriptRoot/windows-pins.ps1" Verify
python -I -B d2r-client/tools/translator_source.py check
python -I -B d2r-client/scripts/native_deps_guard.py --worktree .
python -I -B d2r-client/scripts/bevy_guard.py --worktree .

$triple = 'x86_64-pc-windows-msvc'
if ($ClientOnly) {
    $push = $env:GITHUB_EVENT_NAME -eq 'push' -and $env:GITHUB_REF_TYPE -eq 'tag' -and $env:GITHUB_REF_PROTECTED -eq 'false'
    $retry = $env:GITHUB_EVENT_NAME -eq 'workflow_dispatch' -and $env:GITHUB_REF -ceq 'refs/heads/main' -and $env:CLIENT_TAG -and $env:CLIENT_SHA
    if (!$push -and !$retry) { throw 'Expected an unprotected tag push or a client retry from main' }
    $out = New-Item -ItemType Directory -Path components
} else {
    $out = Get-Item -LiteralPath components
    python -I -B d2r-client/scripts/package_server.py verify "$out/d2-server-stage" --rev $env:SERVER_REV
}
$bin = New-Item -ItemType Directory -Path "$out/target/$triple/release"
# The tagged verifier starts Windows PowerShell, which needs its own
# Microsoft.PowerShell.Security module even when the driver runs in pwsh.
$savedModulePath = $env:PSModulePath
try {
    $env:PSModulePath = [IO.Path]::Combine([Environment]::SystemDirectory, 'WindowsPowerShell\v1.0\Modules')
    python -I -B d2r-client/tools/ci/fetch_dxc.py --out "$out/runtime"
    if ($LASTEXITCODE -ne 0) { throw 'DXC verification failed' }
} finally {
    $env:PSModulePath = $savedModulePath
}
# An older public retry uses that tag's launcher set and inventory code.
$legacy = $ClientOnly -and $env:CLIENT_TAG -and !(Test-Path -LiteralPath 'd2r-client/tools/ci/gateway.rev')
$launchers = if ($legacy) {
    'Play.cmd', 'Play-TCPIP.cmd', 'Play-MadWars.cmd'
} else {
    'Play.cmd', 'Play-1.14d-MadWars.cmd', 'Play-1.14d-Gateway.cmd', 'Play-1.14d-TCPIP.cmd',
    'Play-3.4-Gateway.cmd', 'Play-3.4-TCPIP.cmd', 'LocalRealm.ps1'
}
foreach ($name in $launchers) {
    Copy-Item -LiteralPath "d2r-client/tools/package/$name" -Destination "$out/runtime"
}

function Get-ReleaseRemaps([string] $Workspace) {
    # Resolve relative Cargo paths from the current checkout. Keep the slash
    # on drive roots and cover the verbatim paths produced by canonicalize().
    $prefixes = [Collections.Hashtable]::new([StringComparer]::Ordinal)
    function Add-Prefix([string] $Path, [string] $Destination) {
        if (!$Path) { return }
        $full = [IO.Path]::GetFullPath([IO.Path]::Combine($PWD.Path, $Path))
        $prefixes[$full] = $Destination
        if ($full -match '^[A-Za-z]:\\') {
            $prefixes["\\?\$full"] = $Destination
        } elseif ($full.StartsWith('\\') -and !$full.StartsWith('\\?\')) {
            $prefixes['\\?\UNC\' + $full.Substring(2)] = $Destination
        }
    }
    Add-Prefix $HOME '/user'
    Add-Prefix $env:HOME '/user'
    Add-Prefix $env:USERPROFILE '/user'
    Add-Prefix $env:TEMP '/tmp'
    Add-Prefix $env:TMP '/tmp'
    Add-Prefix $env:RUNNER_TEMP '/tmp'
    Add-Prefix $env:RUNNER_TOOL_CACHE '/tools'
    Add-Prefix "$env:USERPROFILE\.cargo" '/cargo'
    Add-Prefix "$env:USERPROFILE\.rustup" '/rustup'
    Add-Prefix $env:CARGO_HOME '/cargo'
    Add-Prefix $env:RUSTUP_HOME '/rustup'
    Add-Prefix $env:GITHUB_WORKSPACE '/src'
    Add-Prefix $Workspace '/src'
    Add-Prefix $env:CARGO_TARGET_DIR '/target'
    Add-Prefix $env:CARGO_BUILD_TARGET_DIR '/target'
    Add-Prefix $env:CARGO_BUILD_BUILD_DIR '/target'
    # rustc takes the last matching prefix, so nested roots go last.
    foreach ($src in ($prefixes.Keys | Sort-Object Length, { $_ })) {
        "--remap-path-prefix=$src=$($prefixes[$src])"
    }
}

# Each workspace uses its own rust-toolchain.toml, .cargo/config.toml,
# Cargo.lock and target directory. Fetch also fills the offline metadata cache.
$workspace = $PWD.Path
$workspaces = @('d2r-client', 'dxbc-shader-translator')
if (!$legacy) { $workspaces += 'd2-gateway' }
foreach ($ws in $workspaces) {
    Push-Location $ws
    $encoded = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        rustc -Vv
        cargo fetch --locked --target $triple
        $build = @('build', '--frozen', '--release', '--target', $triple)
        $remaps = @(Get-ReleaseRemaps $workspace)
        # Merge into target flags so Cargo preserves each workspace's static
        # CRT and any runner flags. Explicit environment overrides win instead.
        if ($null -ne $encoded -or $null -ne $env:RUSTFLAGS) {
            $prior = $encoded
            if ($null -eq $prior) {
                $prior = $env:RUSTFLAGS.Split(' ', [StringSplitOptions]::RemoveEmptyEntries) -join [char]31
            }
            if ($prior) { $remaps = @($prior) + $remaps }
            $env:CARGO_ENCODED_RUSTFLAGS = $remaps -join [char]31
        } else {
            $build += @('--config', "target.$triple.rustflags=$(ConvertTo-Json -Compress -InputObject $remaps)")
        }
        switch ($ws) {
            'd2r-client' {
                # A retry from main can target a client tagged before the feature rename.
                $worldFeature = python -I -B -c "import tomllib; f = tomllib.load(open('Cargo.toml', 'rb'))['features']; print(*({'world', 'world'} & f.keys()))"
                if ($LASTEXITCODE -ne 0 -or $worldFeature -cnotin 'world', 'world') {
                    throw 'Expected exactly one world feature in the tagged client manifest'
                }
                cargo @build -p d2r-client --bin d2r-client --features $worldFeature
                $env:D2R_REALM_REVISION = if ($ClientOnly -and $env:CLIENT_SHA) { $env:CLIENT_SHA } else { $env:GITHUB_SHA }
                cargo @build -p d2r-realm --bin d2r-realm
                Remove-Item Env:D2R_REALM_REVISION
                Copy-Item -LiteralPath "target/$triple/release/d2r-client.exe", "target/$triple/release/d2r-realm.exe" -Destination $bin
            }
            'd2-gateway' {
                cargo @build -p d2-gateway --bin d2-gateway
                $exe = "target/$triple/release/d2-gateway.exe"
                $env:GATEWAY_SHA256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
                Copy-Item -LiteralPath $exe -Destination "$out/runtime"
                Copy-Item -LiteralPath NOTICE.md -Destination "$out/runtime/gateway-NOTICE.md"
            }
            'dxbc-shader-translator' {
                cargo @build -p dxbc-shader-translator --bin dxbc-shader-translator
                Copy-Item -LiteralPath "target/$triple/release/dxbc-shader-translator.exe" -Destination $bin
            }
        }
    } finally {
        $env:CARGO_ENCODED_RUSTFLAGS = $encoded
        Pop-Location
    }
}

& "$PSScriptRoot/windows-pins.ps1" Verify
python -I -B -X utf8 d2r-client/scripts/package_licences.py collect --worktree . --out "$out/licence-stage" --exe-dir $bin
if (!$ClientOnly) {
    & "$PSScriptRoot/windows-stage.ps1"
    Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value "gateway_sha256=$env:GATEWAY_SHA256" -Encoding utf8
    return
}

# The full gate requires a reviewed server. Emit a distinct ungated record
# for local assembly after verifying just the client inventory.
@'
import json
import os
from pathlib import Path
import re
import sys

root = Path.cwd()
sys.path.insert(0, str(root / "d2r-client/tools/ci"))
import component_inventory as ci
from gate_release import x64

pl, inv, require = ci.licences, ci.package.inventory, ci.require

def check_licences(record, files):
    # release_inventory.verify_licences also needs the server. Mirror its
    # client checks here, using the same reviewed pins and source validators.
    require(files.keys() == inv.CLIENT_FILES and all(data.strip() for data in files.values()),
            "Incomplete client licences")
    revisions = record["revisions"]
    repos = {name: revisions[name] for name in (*pl.OWN_REPOS, pl.TRANSLATOR_REPO)}
    forks = {k: v for k, v in revisions.items() if k.startswith("fork/")}
    require(files["licenses/README.txt"] == pl.readme(repos, forks, inv.PROJECT, [inv.TRANSLATOR + ".exe"], True).encode(),
            "Wrong package licence README")
    require(files["licenses/LICENSE.txt"] == pl.text(root / "d2r-client/LICENSE").encode(), "Wrong project licence")
    for key in inv.CLIENT_FILES:
        if key.startswith("licenses/standard-licences/"):
            require(files[key] == pl.text(pl.TEXTS / Path(key).name).encode(), "Wrong standard licence")
        elif key == "licenses/notices/THIRD-PARTY-SOURCES.txt":
            require(files[key] == pl.ported_index({n.crate for n in pl.PORTED}).encode(), "Wrong source index")
        elif key.startswith("licenses/notices/"):
            require(files[key] == pl.text(root / key.removeprefix("licenses/notices/")).encode(), "Wrong notice")
    require(all(pl.sha(files[f"licenses/{name}"]) == digest for name, digest in inv.CLIENT_DEPENDENCIES.items()),
            "Wrong program crate list or dependency licences")
    inventories = {}
    for prog in pl.PROGRAMS:
        crates = files[f"licenses/crates/{prog.exe}.txt"].decode()
        inventories[prog.exe] = inv._crate_rows(crates, record["programs"][prog.exe]["crates"])
        row = inv._crate(crates, prog.package)
        require(row[1] == inv.PROJECT and row[-1] == "own",
                "Wrong program licence")
        if prog.package == "d2r-client":
            inv._reader(root, pl, files, crates)
    require(forks.items() == inv._linked_forks(pl, inventories), "Unexpected linked forks")
    inv._mpl(root, pl, files, inventories)
    inv._translator(root, pl, record, files, repos[pl.TRANSLATOR_REPO], inventories[inv.TRANSLATOR + ".exe"])
    require(files["licenses/DXC.txt"] == pl.dxc_note().encode(), "Wrong DXC notice")

def stage(env):
    base = root / "components"
    src = ci.layout.sources(root=root)
    sources = ci.layout.flat(src)
    retry = env["GITHUB_EVENT_NAME"] == "workflow_dispatch"
    tag = env["CLIENT_TAG"] if retry else env["GITHUB_REF_NAME"]
    sha = env["CLIENT_SHA"] if retry else env["GITHUB_SHA"]
    require(not src["problems"] and src["repos"].keys() == ci.REPOS and src["forks"].keys() <= set(ci.layout.FORKS)
            and all(re.fullmatch("[0-9a-f]{40}", value) for value in sources.values())
            and sources["d2r-client"] == sha, "Wrong source revisions")
    require(re.fullmatch("[0-9]+", env["GITHUB_RUN_ID"]) and re.fullmatch("[0-9]+", env["GITHUB_RUN_ATTEMPT"])
            and env["VERSION"] and env["VERSION"] == tag.removeprefix("v"), "Wrong build inputs")
    dxc = pl.dxc_pins()
    require(dict(ci.fetch_dxc.MEMBERS.values()) == dxc, "DXC download and packaging pins differ")
    expected = {f"{ci.RELEASE}/{p.exe}" for p in pl.PROGRAMS}
    expected.update(f"runtime/{name}" for name in (*dxc, *ci.LAUNCHERS))
    legacy = retry and not (root / "d2r-client/tools/ci/gateway.rev").exists()
    if not legacy:
        expected.update(f"runtime/{name}" for name in ci.GATEWAY_FILES)
    expected.update(f"licence-stage/{name}" for name in (pl.STAGE_JSON, *ci.CLIENT_FILES))
    found = ci.inventory(base, expected, downloaded=False)
    hashes = {name: ci.component_hash(base / name) for name in sorted(found)}
    binaries = {p.exe: hashes[f"{ci.RELEASE}/{p.exe}"] for p in pl.PROGRAMS}
    for name in binaries:
        x64(base / ci.RELEASE / name)
    require(not ci.gate.client_stack_problem((base / ci.RELEASE / "d2r-client.exe").read_bytes()),
            "Wrong client stack reserve")
    record, files = ci.client_record(root, base / "licence-stage", sources, binaries)
    require(all(hashes[f"licence-stage/{name}"] == digest for name, digest in record["files"].items()),
            "Licence files changed during staging")
    check_licences(record, files)
    runtime = base / "runtime"
    pl.verify_dxc({name: (runtime / name).read_bytes() for name in dxc})
    for name in ci.LAUNCHERS:
        require((runtime / name).read_bytes() == ci.package.launcher_bytes(name), "Wrong launcher input")
    build = {"job": env["GITHUB_RUN_ID"], "attempt": env["GITHUB_RUN_ATTEMPT"], "version": env["VERSION"],
             "revisions": sources, "sha256": hashes}
    if not legacy:
        build["revisions"]["d2-gateway"] = ci.verify_gateway(root, hashes, env)
    if retry:
        build.update(client_tag=tag, workflow_sha=env["GITHUB_SHA"])
    with (base / "build.json").open("x", encoding="utf-8") as file:
        file.write(json.dumps(build, indent=2, sort_keys=True) + "\n")

try:
    stage(os.environ)
except (ci.Refused, inv.InventoryError) as error:
    sys.exit(f"Client component upload refused: {error}")
except (Exception, SystemExit):
    sys.exit("Client component upload refused: invalid or unreadable inputs")
'@ | python -I -B -X utf8 -
if ($LASTEXITCODE -ne 0) { throw 'Windows client component staging failed' }
