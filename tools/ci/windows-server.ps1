# Download only the reviewed server release. This step has no Cargo invocation,
# executes no repository Python modules and never runs the downloaded program.
$ErrorActionPreference = 'Stop'
@'
import hashlib
import http.client
import io
import json
import os
from pathlib import Path
import re
from urllib.parse import urlsplit
import zipfile

tag = os.environ["SERVER_TAG"]
rev = os.environ["SERVER_REV"].lower()
digest = os.environ["SERVER_SHA256"].lower()
if not re.fullmatch(r"v[A-Za-z0-9][A-Za-z0-9.+-]*", tag) or not re.fullmatch("[0-9a-f]{40}", rev):
    raise SystemExit("Set D2_SERVER_RELEASE_TAG and D2_SERVER_REV to a reviewed server tag and full commit")
if not re.fullmatch("[0-9a-f]{64}", digest):
    raise SystemExit("Set D2_SERVER_RELEASE_SHA256 to the reviewed SHA-256 of d2-server-windows-x64.zip")

token = os.environ.pop("D2_READ_TOKEN", "")
asset_name = "d2-server-windows-x64.zip"
max_size = 128 * 1024 * 1024

def fetch(path, *, asset=False, limit=1024*1024):
    # http.client never follows redirects. Only the fixed API origin can
    # receive the token. A signed asset URL needs no credentials.
    host = "api.github.com"
    target = "/repos/5andr0/d2-server/" + path
    headers = {"User-Agent": "windows-release", "Accept": "application/octet-stream" if asset else "application/vnd.github+json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    for attempt in range(2):
        connection = http.client.HTTPSConnection(host, timeout=90)
        try:
            connection.request("GET", target, headers=headers)
            response = connection.getresponse()
            if response.status == 200:
                data = response.read(limit + 1)
                if len(data) > limit:
                    raise SystemExit("Server release response exceeds its size limit")
                return data if asset else json.loads(data)
            if asset and not attempt and response.status == 302:
                url = urlsplit(response.getheader("Location", ""))
                if url.scheme != "https" or url.netloc not in ("release-assets.githubusercontent.com", "objects.githubusercontent.com"):
                    raise SystemExit("Unexpected GitHub release asset redirect")
                host, target = url.netloc, url.path + "?" + url.query
                headers = {"User-Agent": "windows-release"}
                continue
            raise SystemExit(f"GitHub server release lookup failed (HTTP {response.status})")
        except (OSError, ValueError, http.client.HTTPException):
            raise SystemExit("GitHub server release download failed") from None
        finally:
            connection.close()

obj = fetch(f"git/ref/tags/{tag}")["object"]
for _ in range(8):
    if obj["type"] != "tag":
        break
    if not re.fullmatch("[0-9a-f]{40}", obj["sha"]):
        raise SystemExit("Invalid annotated tag object")
    obj = fetch("git/tags/" + obj["sha"])["object"]
if obj["type"] != "commit" or obj["sha"] != rev:
    raise SystemExit("Server tag does not resolve to the pinned commit")
release = fetch(f"releases/tags/{tag}")
if release["tag_name"] != tag or release["draft"]:
    raise SystemExit("Expected a published server release at the pinned tag")

def download(name, limit):
    matches = [a for a in release["assets"] if a["name"] == name and a["state"] == "uploaded"]
    if len(matches) != 1 or not isinstance(matches[0]["id"], int):
        raise SystemExit(f"Expected one server release asset named {name}")
    return fetch(f"releases/assets/{matches[0]['id']}", asset=True, limit=limit)

checksum = download(asset_name + ".sha256", 4096).decode("utf-8-sig").strip()
if not re.fullmatch(digest + r"(?:[ \t]+\*?" + re.escape(asset_name) + ")?", checksum, re.I):
    raise SystemExit("Server checksum file differs from the reviewed digest")
archive = download(asset_name, max_size)
if hashlib.sha256(archive).hexdigest() != digest:
    raise SystemExit("Server ZIP differs from the reviewed digest")

# Keep this allowlist local to the isolated, credentialled download step.
required = {"d2-server.exe", "REVISION", "server-stage.json"}
required.update("licenses/d2-server/" + name for name in (
    "LICENSE.txt", "README.txt", "crates.txt", "crate-licences.txt", "standard-licences/MIT.txt",
    "notices/d2-server/NOTICE.md", "notices/d2-proto/NOTICE.md", "notices/casc-reader-rs/NOTICE.md",
))
directories = {parent.as_posix() + "/" for name in required for parent in Path(name).parents if parent != Path(".")}
members = {}
stage = Path("components/d2-server-stage")
stage.mkdir(parents=True)
with zipfile.ZipFile(io.BytesIO(archive)) as z:
    if sum(info.file_size for info in z.infolist()) > max_size:
        raise SystemExit("Server stage exceeds its size limit")
    for info in z.infolist():
        name = info.orig_filename
        if name != info.filename:
            raise SystemExit("Unsafe file name in server release")
        if info.is_dir():
            if name not in directories or info.file_size:
                raise SystemExit("Unexpected directory in server release")
            directories.remove(name)
            continue
        if name not in required:
            raise SystemExit("Unexpected file in server release")
        required.remove(name)
        data = z.read(info)
        members[name] = hashlib.sha256(data).hexdigest()
        dest = stage / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        with dest.open("xb") as file:
            file.write(data)
    if required:
        raise SystemExit("Incomplete server stage")

# Hash the ZIP member bytes above, never the mutable extracted tree. Only this
# step's output travels independently of components to both inventory checks.
rows = "".join(f"{members[name]}  {name}\n" for name in sorted(members))
with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
    print("server_members_sha256=" + hashlib.sha256(rows.encode("ascii")).hexdigest(), file=output)
'@ | python -I -B -X utf8 -
if ($LASTEXITCODE -ne 0) { throw 'Server release verification failed' }
