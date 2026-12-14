param(
    [Parameter(Mandatory)]
    [ValidateSet('PublicClient', 'Client', 'Dependencies', 'Verify')]
    [string] $Phase
)
$ErrorActionPreference = 'Stop'

# The first two calls supply checkout refs. Verify re-reads them from the
# checked out trees before compilation and before staging. No credentials here.
@'
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib

root = Path.cwd()
client = root / "d2r-client"

def full(name, rev):
    if not re.fullmatch("[0-9a-fA-F]{40}", rev or ""):
        raise SystemExit(f"{name} must be a full 40-digit commit SHA")
    return rev.lower()

def version_of(tag):
    # SemVer with an optional lowercase v. Numeric prerelease identifiers
    # follow the same leading-zero rule as major, minor and patch.
    number = r"(?:0|[1-9][0-9]*)"
    pre = rf"(?:{number}|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
    version = tag.removeprefix("v")
    if not re.fullmatch(rf"{number}\.{number}\.{number}(?:-{pre}(?:\.{pre})*)?"
                        r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?", version):
        raise SystemExit("Expected a version tag such as v1.2.3, 1.2.3 or v1.2.3-rc.1")
    return version

def server_release():
    keys = ("SERVER_REV", "SERVER_TAG", "SERVER_SHA256")
    values = [os.environ.get(key, "") for key in keys]
    overrides = [os.environ.get("OVERRIDE_" + key, "") for key in keys]
    if any(overrides):
        if os.environ["GITHUB_EVENT_NAME"] != "workflow_dispatch" or not all(overrides):
            raise SystemExit("Dispatch overrides require server_rev, server_tag and server_sha256 together")
        values = overrides
    rev, tag, digest = values
    if not (re.fullmatch("[0-9a-fA-F]{40}", rev)
            and re.fullmatch(r"v[A-Za-z0-9][A-Za-z0-9.+-]*", tag)
            and re.fullmatch("[0-9a-fA-F]{64}", digest)):
        raise SystemExit("Set D2_SERVER_REV (full commit), D2_SERVER_RELEASE_TAG (v...) and "
                         "D2_SERVER_RELEASE_SHA256 (ZIP digest) together for one reviewed release")
    return {"SERVER_REV": rev.lower(), "SERVER_TAG": tag, "SERVER_SHA256": digest.lower()}

def output(**pins):
    values = {key: full(key, value) for key, value in pins.items()}
    if sys.argv[1] in ("Client", "PublicClient"):
        public = sys.argv[1] == "PublicClient"
        if public:
            values["sha"] = client_sha
        if public or os.environ["GITHUB_EVENT_NAME"] == "push":
            values["version"] = version_of(retry_tag or os.environ["GITHUB_REF_NAME"])
        if not public:
            server = server_release()
            values.update(server=server["SERVER_REV"], server_tag=server["SERVER_TAG"],
                          server_sha256=server["SERVER_SHA256"])
            with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as file:
                for key, value in server.items():
                    print(f"{key}={value}", file=file)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
        for key, value in values.items():
            print(f"{key}={value}", file=file)
    raise SystemExit(0)

def verify(repo, rev):
    if layout.head(repo) != rev or layout.git(repo, "status", "--porcelain"):
        raise SystemExit(f"Expected clean checkout of {repo.name} at {rev}")

# Validate the independent pin and the exact local tag before importing any
# code from the tagged checkout. Repeat on dependency resolution and both checks.
event = os.environ["GITHUB_EVENT_NAME"]
retry_tag = os.environ.get("CLIENT_TAG", "")
client_sha = full("client", os.environ["GITHUB_SHA"])
if retry_tag or os.environ.get("CLIENT_SHA"):
    if (sys.argv[1] == "Client" or event != "workflow_dispatch" or os.environ["GITHUB_REF"] != "refs/heads/main"
            or not retry_tag):
        raise SystemExit("Client retry requires a tag and dispatch from main")
    version_of(retry_tag)
    client_sha = full("client", os.environ.get("CLIENT_SHA"))
    for ref in ("HEAD", f"refs/tags/{retry_tag}"):
        actual = subprocess.check_output(["git", "-C", str(client), "rev-parse", "--verify", ref + "^{commit}"],
                                         text=True).strip()
        if actual != client_sha:
            raise SystemExit("Client tag or checkout differs from the resolved commit")
elif sys.argv[1] == "PublicClient" and (event != "push" or os.environ["GITHUB_REF_TYPE"] != "tag"
                                       or os.environ["GITHUB_REF_PROTECTED"].lower() != "false"):
    raise SystemExit("Public client components require an unprotected tag push or a main retry")

sys.path[:0] = [str(client / "tools"), str(client / "scripts")]
import d2layout as layout

verify(client, client_sha)
pins = layout.repo_pins(client)
translator = layout.translator_pin(client)
# Only an explicitly retried older public tag can predate the gateway.
pin = client / "tools/ci/gateway.rev"
gateway = None
if pin.is_file():
    raw = pin.read_bytes()
    if not re.fullmatch(rb"[0-9a-f]{40}\n", raw) or raw == b"0" * 40 + b"\n":
        raise SystemExit("Expected one full gateway commit in tools/ci/gateway.rev")
    gateway = raw[:-1].decode("ascii")
elif not retry_tag:
    raise SystemExit("Missing tools/ci/gateway.rev")
if sys.argv[1] in ("Client", "PublicClient"):
    output(engine=pins["d2r-engine"], proto=pins["d2-proto"], translator=translator,
           **({"gateway": gateway} if gateway else {}))

engine = root / "d2r-engine"
verify(engine, pins["d2r-engine"])
casc = layout.repo_pins(engine)["casc-reader-rs"]
if sys.argv[1] == "Dependencies":
    output(casc=casc)

verify(root / "d2-proto", pins["d2-proto"])
verify(root / "casc-reader-rs", casc)
verify(root / layout.TRANSLATOR_REPO, full("translator", translator))

sources = layout.sources(root=root)
if sources["problems"]:
    raise SystemExit("\n".join(sources["problems"]))

# Each workspace may fetch only its own pinned public git sources, without credentials.
forks = {name: rev for name, rev in sources["forks"].items() if name in layout.FORKS}
allowed = {client: forks, root / layout.TRANSLATOR_REPO: forks}
if gateway:
    repo = root / "d2-gateway"
    verify(repo, gateway)
    allowed[repo] = {"d2-proto": full("gateway protocol", layout.repo_pins(repo)["d2-proto"])}
for ws, dependencies in allowed.items():
    lock = tomllib.loads((ws / "Cargo.lock").read_text(encoding="utf-8"))
    for package in lock["package"]:
        source = package.get("source", "")
        if source.startswith("git+") and not any(
            source == f"git+{layout.GITHUB_HTTPS}{name}?rev={rev}#{rev}"
            for name, rev in dependencies.items()
        ):
            raise SystemExit(f"Unexpected git dependency for {package['name']} in {ws.name}")
for name, rev in layout.flat(sources).items():
    print(name, rev)
'@ | python -I -B -X utf8 - $Phase
if ($LASTEXITCODE -ne 0) { throw "Windows source validation failed ($Phase)" }
