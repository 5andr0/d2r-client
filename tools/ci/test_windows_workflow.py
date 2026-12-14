"""Offline Windows workflow checks. Run python -I -B tools/ci/test_windows_workflow.py."""
import contextlib
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import unittest
from unittest.mock import Mock, patch


CI = Path(__file__).resolve().parent
sys.path.insert(0, str(CI))
import test_component_inventory as fixtures

WORKFLOW = (CI.parents[1] / ".github/workflows/windows.yml").read_text(encoding="utf-8")
HEADER, JOBS = WORKFLOW.split("\n  client-components:\n")
PUBLIC, FULL = JOBS.split("\n  build:\n")
BUILD, REST = FULL.split("\n  gate:\n")
GATE, PUBLISH = REST.split("\n  publish:\n")
SERVER = dict(SERVER_REV="a" * 40, SERVER_TAG="v1.2.3", SERVER_SHA256="b" * 64)
MEMBERS_SHA256 = "0123456789abcdef" * 4
OVERRIDE = dict(OVERRIDE_SERVER_REV="C" * 40, OVERRIDE_SERVER_TAG="v2.0.0-RC.1+build",
                OVERRIDE_SERVER_SHA256="D" * 64)


def embedded(name):
    return (CI / name).read_text(encoding="utf-8").split("@'\n")[1].split("\n'@")[0]


class WorkflowTests(unittest.TestCase):
    def test_job_boundaries(self):
        self.assertIn("permissions:\n  contents: read", HEADER)
        self.assertEqual(WORKFLOW.count("contents: write"), 1)
        self.assertIn("contents: write", PUBLISH)
        self.assertNotIn("actions/checkout", PUBLISH)
        self.assertIn("shell: pwsh", BUILD)
        self.assertIn("shell: pwsh", PUBLISH)
        self.assertNotIn("shell: pwsh", GATE)
        self.assertEqual(GATE.count("shell: powershell"), GATE.count("run: "))
        first, rest = GATE.split("    steps:\n", 1)[1].split("\n      - name: ", 1)
        self.assertIn("Reserve a clean gate workspace", first)
        self.assertLess(first.index("::add-mask::"), first.index("New-Item"))
        self.assertNotIn("D2R_RELEASE_SAVES", BUILD + rest + PUBLISH)
        for job in GATE, PUBLISH:
            self.assertIn("github.event_name == 'push' && github.ref_type == 'tag' && github.ref_protected", job)
        self.assertIn("artifact-ids: ${{ needs.build.outputs.components }}", GATE)
        self.assertIn("artifact-ids: ${{ needs.gate.outputs.release }}", PUBLISH)
        self.assertLess(BUILD.index("windows-pins.ps1 Client"), BUILD.index("repository:"))
        for key, var, output in (("SERVER_REV", "D2_SERVER_REV", "server"),
                                 ("SERVER_TAG", "D2_SERVER_RELEASE_TAG", "server_tag"),
                                 ("SERVER_SHA256", "D2_SERVER_RELEASE_SHA256", "server_sha256")):
            self.assertIn(" " + key + ": ${{ vars." + var + " }}", BUILD)
            self.assertIn("OVERRIDE_" + key + ": ${{ inputs." + key.lower() + " }}", BUILD)
            self.assertIn(output + ": ${{ steps.client.outputs." + output + " }}", BUILD)
            self.assertIn(key + ": ${{ needs.build.outputs." + output + " }}", GATE)

    def test_public_job_isolated_from_full_stages(self):
        self.assertIn("      client_tag:\n", HEADER)
        self.assertIn("(github.event_name == 'push' && github.ref_type == 'tag' && !github.event.deleted "
                      "&& !github.ref_protected) ||\n"
                      "      (github.event_name == 'workflow_dispatch' && inputs.client_tag != '')", PUBLIC)
        self.assertIn("if: (github.event_name == 'workflow_dispatch' && inputs.client_tag == '') || "
                      "(github.event_name == 'push' && github.ref_type == 'tag' && !github.event.deleted "
                      "&& github.ref_protected)\n", BUILD)
        self.assertIn("runs-on: windows-2025", PUBLIC)
        self.assertIn("needs: build\n", GATE)
        self.assertIn("needs: [build, gate]\n", PUBLISH)
        for key in ("secrets", "token:", "server", "self-hosted", "permissions:", "environment:", "needs:",
                    "continue-on-error", "test_", "cargo test"):
            self.assertNotIn(key, PUBLIC.replace("GITHUB_SERVER_URL", "").lower())
        self.assertEqual(PUBLIC.count("uses: actions/checkout@"), 7)
        self.assertEqual(PUBLIC.count("persist-credentials: false"), 7)
        self.assertLess(PUBLIC.index("id: retry"), PUBLIC.index("actions/checkout@"))
        self.assertIn("ref: ${{ github.sha }}\n          path: runner", PUBLIC)
        self.assertIn("ref: ${{ steps.retry.outputs.ref || github.sha }}\n          path: d2r-client", PUBLIC)
        self.assertIn("DRIVER: ${{ github.event_name == 'workflow_dispatch' && 'runner' || 'd2r-client' }}", PUBLIC)
        self.assertEqual(PUBLIC.count('run: \'& "./$env:DRIVER/tools/ci/'), 3)
        self.assertLess(PUBLIC.index('windows-pins.ps1" PublicClient'), PUBLIC.index("repository:"))
        self.assertIn('windows-pins.ps1" Dependencies', PUBLIC)
        self.assertEqual(PUBLIC.count("${{ inputs.client_tag }}"), 1)
        self.assertIn("REQUESTED_TAG: ${{ inputs.client_tag }}", PUBLIC)
        for repo, source in (("d2r-engine", "client.outputs.engine"), ("d2-proto", "client.outputs.proto"),
                             ("dxbc-shader-translator", "client.outputs.translator"), ("casc-reader-rs", "deps.outputs.casc")):
            self.assertIn("repository: 5andr0/" + repo + "\n          ref: ${{ steps." + source + " }}", PUBLIC)
        before, upload = PUBLIC.split("uses: actions/upload-artifact@")
        self.assertIn("VERSION: ${{ steps.client.outputs.version }}", before)
        self.assertIn('windows-build.ps1" -ClientOnly', before)
        self.assertIn("windows-x64-client-components-${{ steps.client.outputs.sha }}-${{ github.run_attempt }}", upload)
        self.assertIn("path: components/", upload)
        self.assertIn("if-no-files-found: error", upload)
        self.assertIn("if: steps.components.outputs.artifact-id == ''", upload)
        script = (CI / "windows-build.ps1").read_text(encoding="utf-8")
        self.assertNotIn("cargo test", script)
        self.assertEqual(script.count('windows-pins.ps1" Verify'), 2)
        self.assertIn("} else {\n    $out = Get-Item -LiteralPath components\n    python -I -B "
                      "d2r-client/scripts/package_server.py verify", script)
        self.assertIn("if ($LASTEXITCODE -ne 0) { throw", script)

    def test_gateway_checkout_and_digest_handoff(self):
        for job, ref in ((PUBLIC, "steps.client"), (BUILD, "steps.client"), (GATE, "needs.build")):
            step, = [s for s in job.split("\n      - name: ") if "repository: 5andr0/d2-gateway" in s]
            self.assertIn("ref: ${{ " + ref + ".outputs.gateway }}", step)
            self.assertIn("persist-credentials: false", step)
            self.assertNotIn("token:", step)
        self.assertIn("gateway: ${{ steps.client.outputs.gateway }}", BUILD)
        self.assertIn("gateway_sha256: ${{ steps.compile.outputs.gateway_sha256 }}", BUILD)
        self.assertIn("GATEWAY_SHA256: ${{ needs.build.outputs.gateway_sha256 }}", GATE)
        self.assertIn("if: steps.client.outputs.gateway != ''", PUBLIC)

    def test_retry_resolves_only_the_exact_tag_before_checkout(self):
        body = textwrap.dedent(PUBLIC.split("run: |\n", 1)[1].split("\n      - name:", 1)[0])
        self.assertNotIn("${{", body)
        sha = "2aa5baf366379268e9586af0364886dc120f016e"
        ref = "refs/tags/v0.0.1"
        with tempfile.TemporaryDirectory() as temp:
            env, outputs = Path(temp) / "env", Path(temp) / "outputs"

            def resolve(tag, rows, branch="refs/heads/main", *, reject=False):
                inputs = dict(REQUESTED_TAG=tag, GITHUB_REF=branch, GITHUB_SERVER_URL="https://example.invalid",
                              GITHUB_REPOSITORY="org/project", GITHUB_OUTPUT=str(outputs), GITHUB_ENV=str(env))
                with patch.dict(os.environ, inputs, clear=True), patch.object(subprocess, "check_output",
                                                                             return_value=rows) as git:
                    if reject:
                        with self.assertRaises(SystemExit):
                            exec(body, {})
                        self.assertFalse(env.exists() or outputs.exists())
                        if not rows:
                            git.assert_not_called()
                        return
                    exec(body, {})
                    name = "refs/tags/" + tag
                    git.assert_called_once_with(["git", "ls-remote", "--tags", "--exit-code",
                                                 "https://example.invalid/org/project.git", name, name + "^{}"],
                                                text=True)
                    self.assertEqual(env.read_text(), f"CLIENT_TAG={tag}\nCLIENT_SHA={sha}\n")
                    self.assertEqual(outputs.read_text(), f"ref={name}\n")
                    env.unlink()
                    outputs.unlink()

            for tag in ("", "v1.2.3\n", "v1.2.3\nX=1", "v01.2.3", "V1.2.3", "v1.2.3-01", "v1.2.3+",
                       "v1.2.3;exit", "v1.2.3$(id)", "refs/tags/v0.0.1", "v1.2.3/feature", "1.2.3-rc..1"):
                resolve(tag, "", reject=True)
            resolve("v0.0.1", "", "refs/tags/main", reject=True)
            row = f"{sha}\t{ref}\n"
            for bad in (row * 2, row.replace(sha, "f" * 40), row.replace(sha, "abc"), row.replace(ref, ref + "^{}"),
                        row.replace("tags", "heads"), row + row.replace(ref, ref + "-rc")):
                resolve("v0.0.1", bad, reject=True)
            resolve("v0.0.1", row)
            resolve("v0.0.1", f"{'f' * 40}\t{ref}\n{sha}\t{ref}^{{}}\n")
            resolve("1.2.3-rc.1+build.03", f"{sha}\trefs/tags/1.2.3-rc.1+build.03\n")

    def test_retry_rechecks_commit_and_tag(self):
        sha = "2aa5baf366379268e9586af0364886dc120f016e"
        retry = dict(CLIENT_TAG="v0.0.1", CLIENT_SHA=sha, GITHUB_REF="refs/heads/main")
        with patch.object(subprocess, "check_output", return_value=sha) as git:
            env, outputs = self.pins(retry, tag="main", phase="PublicClient", head=sha)
            self.assertEqual(env, {})
            self.assertEqual((outputs["version"], outputs["sha"]), ("0.0.1", sha))
            self.assertEqual([c.args[0][-1] for c in git.call_args_list], ["HEAD^{commit}", "refs/tags/v0.0.1^{commit}"])
            self.pins(retry, tag="main", phase="PublicClient", rejected=True)
            self.pins(retry | SERVER, tag="main", rejected=True)
            for bad in (dict(CLIENT_TAG=""), dict(CLIENT_TAG="v1.02.3"), dict(CLIENT_SHA=""),
                        dict(CLIENT_SHA="a" * 39), dict(GITHUB_REF="refs/heads/other")):
                self.pins(retry | bad, phase="PublicClient", head=sha, rejected=True)
        for phase in ("PublicClient", "Dependencies", "Verify"):
            for refs in (["e" * 40], [sha, "e" * 40]):
                with patch.object(subprocess, "check_output", side_effect=refs):
                    self.pins(retry, tag="main", phase=phase, head=sha, rejected=True)

    @unittest.skipUnless(sys.platform == "win32", "requires Windows PowerShell")
    def test_dxc_module_scope(self):
        script = (CI / "windows-build.ps1").read_text(encoding="utf-8")
        body = script[script.index("$savedModulePath ="):script.index("$legacy =")]
        harness = r"""
        $ErrorActionPreference = 'Stop'
        $out = 'components'
        $env:PSModulePath = 'fixture'
        function python {
            $script:called++
            if (($args -join ' ') -cne '-I -B d2r-client/tools/ci/fetch_dxc.py --out components/runtime') {
                throw 'wrong verifier'
            }
            if ($env:PSModulePath -ine "$env:SystemRoot\System32\WindowsPowerShell\v1.0\Modules") {
                throw 'wrong module path'
            }
            $global:LASTEXITCODE = $code
        }
        foreach ($code in 0,1) {
            $script:called = 0
            try {
        """ + body + r"""
                if ($code) { throw 'accepted failed verification' }
            } catch {
                if (!$code -or $_.Exception.Message -ne 'DXC verification failed') { throw }
            }
            if ($script:called -ne 1 -or $env:PSModulePath -cne 'fixture') { throw 'wrong verification scope' }
        }
        exit 0
        """
        run = subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", harness],
                             capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)

    def test_public_pins_without_server(self):
        inputs = dict(GITHUB_REF_PROTECTED="false", GITHUB_REF_TYPE="tag")
        for tag in "v0.0.1", "1.2.3-rc.1+build.03":
            env, outputs = self.pins(inputs, "push", tag, phase="PublicClient")
            self.assertEqual(env, {})
            self.assertEqual(outputs, dict(engine="f" * 40, proto="1" * 40, translator="e" * 40,
                                           gateway=fixtures.GATEWAY_REV, sha="e" * 40, version=tag.removeprefix("v")))
        for tag in "v1.02.3", "v1.2.3-01", "v1.2", "v1.2.3\nNEXT=1":
            self.pins(inputs, "push", tag, phase="PublicClient", rejected=True)
        for overrides in ({"GITHUB_REF_PROTECTED": "true"}, {"GITHUB_REF_TYPE": "branch"}):
            self.pins(inputs | overrides, "push", phase="PublicClient", rejected=True)
        self.pins(inputs, phase="PublicClient", rejected=True)
        self.pins({}, "push", rejected=True)

    def test_server_members_digest_handoff(self):
        # Inspect the actual step and job scopes. A matching expression in a different
        # step would leave staging without an independent digest on manual dispatch.
        header, *steps = BUILD.split("\n      - name: ")
        outputs = header.split("\n    outputs:\n", 1)[1].split("\n    env:\n", 1)[0]
        source = "${{ steps.server.outputs.server_members_sha256 }}"
        self.assertIn("      server_members_sha256: " + source, outputs.splitlines())
        download, = [step for step in steps if "run: ./d2r-client/tools/ci/windows-server.ps1" in step]
        compile_step, = [step for step in steps if "run: ./d2r-client/tools/ci/windows-build.ps1" in step]
        self.assertLess(steps.index(download), steps.index(compile_step))
        self.assertIn("        id: server", download.splitlines())
        self.assertNotIn("if:", download)
        self.assertIn("          D2_READ_TOKEN: ${{ secrets.D2_READ_TOKEN }}", download.splitlines())
        self.assertNotIn("D2_READ_TOKEN", compile_step)
        self.assertIn("        env:\n          SERVER_MEMBERS_SHA256: " + source + "\n", compile_step)

        gate_env = GATE.split("\n    steps:\n", 1)[0].split("\n    env:\n", 1)[1]
        self.assertIn("      SERVER_MEMBERS_SHA256: ${{ needs.build.outputs.server_members_sha256 }}",
                      gate_env.splitlines())
        # No dispatch override, alternate env binding or publication input.
        self.assertEqual(sum("server_members_sha256" in line.lower() for line in WORKFLOW.splitlines()), 3)

    def test_gateway_pin_required_except_on_older_retry(self):
        for bad in ("main", "0" * 40, "a" * 39, "a" * 41, "a" * 40 + "\nextra=foo"):
            self.pins(SERVER, gateway=bad, rejected=True)
        self.pins(SERVER, gateway=None, rejected=True)
        retry = dict(CLIENT_TAG="v0.0.1", CLIENT_SHA="e" * 40, GITHUB_REF="refs/heads/main")
        with patch.object(subprocess, "check_output", return_value=retry["CLIENT_SHA"]):
            _, outputs = self.pins(retry, phase="PublicClient", gateway=None)
            self.assertNotIn("gateway", outputs)

    def pins(self, values, event="workflow_dispatch", tag="v1.2.3", *, phase="Client", rejected=False,
             head="e" * 40, gateway=fixtures.GATEWAY_REV):
        # Execute the actual embedded Client phase with clean, synthetic checkouts.
        layout = Mock()
        layout.head.return_value = head
        layout.translator_pin.return_value = "e" * 40
        layout.git.return_value = ""
        layout.repo_pins.return_value = {"d2r-engine": "f" * 40, "d2-proto": "1" * 40}
        with tempfile.TemporaryDirectory() as temp:
            env, outputs = Path(temp) / "env", Path(temp) / "outputs"
            if gateway is not None:
                fixtures.write(Path(temp) / "d2r-client/tools/ci/gateway.rev", (gateway + "\n").encode())
            inputs = dict(GITHUB_EVENT_NAME=event, GITHUB_REF_NAME=tag, GITHUB_SHA="e" * 40,
                          GITHUB_ENV=str(env), GITHUB_OUTPUT=str(outputs), **values)
            with contextlib.chdir(temp), patch.dict(os.environ, inputs, clear=True), patch.dict(sys.modules, d2layout=layout), \
                    patch.object(sys, "argv", ["-", phase]), patch.object(sys, "path", sys.path.copy()), \
                    self.assertRaises(SystemExit) as result:
                exec(embedded("windows-pins.ps1"), {})
            if rejected:
                self.assertNotEqual(result.exception.code, 0)
                self.assertFalse(env.exists() or outputs.exists())
                return
            self.assertEqual(result.exception.code, 0)
            return [dict(line.split("=", 1) for line in path.read_text().splitlines()) if path.exists() else {}
                    for path in (env, outputs)]

    def test_complete_releases(self):
        for tag in "1.2.3", "v1.2.3-rc.1+build.03":
            env, outputs = self.pins(SERVER, "push", tag)
            self.assertEqual(outputs["version"], tag.removeprefix("v"))
            self.assertEqual(env, SERVER)
        for values in SERVER, OVERRIDE, SERVER | OVERRIDE:
            env, outputs = self.pins(values)
            expected = SERVER if values == SERVER else dict(SERVER_REV="c" * 40, SERVER_TAG="v2.0.0-RC.1+build",
                                                             SERVER_SHA256="d" * 64)
            self.assertEqual(env, expected)
            self.assertEqual([outputs[k] for k in ("server", "server_tag", "server_sha256")], list(env.values()))
            self.assertNotIn("version", outputs)

    def test_no_mixed_or_malformed_releases(self):
        for key in SERVER:
            self.pins(SERVER | {key: ""}, "push", rejected=True)
            self.pins(SERVER | OVERRIDE | {"OVERRIDE_" + key: ""}, rejected=True)
            self.pins(SERVER | {"OVERRIDE_" + key: OVERRIDE["OVERRIDE_" + key]}, rejected=True)
        for bad in ({"SERVER_REV": "a" * 39}, {"SERVER_TAG": "v1\nNEXT=1"}, {"SERVER_SHA256": "x" * 64}):
            self.pins(SERVER | bad, rejected=True)
        self.pins({}, rejected=True)
        self.pins(SERVER | OVERRIDE, "push", rejected=True)
        self.pins(SERVER, "push", "v1.02.3", rejected=True)

    def test_component_check_precedes_first_upload_on_both_triggers(self):
        # test_component_inventory.py exercises the actual staging and runtime handoff.
        before_upload, upload = BUILD.split("uses: actions/upload-artifact@", 1)
        self.assertIn("path: components/", upload)
        compile_step = before_upload.split("\n      - name: ")[-2]
        self.assertIn("run: ./d2r-client/tools/ci/windows-build.ps1", compile_step)
        self.assertNotIn("if:", compile_step)
        self.assertNotIn("continue-on-error:", before_upload)
        build = (CI / "windows-build.ps1").read_text(encoding="utf-8")
        self.assertIn('if (!$ClientOnly) {\n    & "$PSScriptRoot/windows-stage.ps1"\n'
                      '    Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value "gateway_sha256=$env:GATEWAY_SHA256" '
                      '-Encoding utf8\n    return\n}', build)
        wrapper = (CI / "windows-stage.ps1").read_text(encoding="utf-8")
        self.assertIn("& python -I -B -X utf8 (Join-Path $PSScriptRoot 'component_inventory.py')", wrapper)
        self.assertIn("if ($LASTEXITCODE -ne 0) { throw", wrapper)

    @unittest.skipUnless(sys.platform == "win32", "requires Windows PowerShell")
    def test_workspace_masks_before_reservation(self):
        body = textwrap.dedent(GATE.split("run: |\n", 1)[1].split("\n      - name:", 1)[0])
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "private%runner"
            root.mkdir()
            reserve = root / "reserve.ps1"
            reserve.write_text(body, encoding="ascii")
            inputs = dict(GITHUB_WORKSPACE=str(root), RUNNER_WORKSPACE=str(root.parent),
                          RUNNER_TEMP=str(root / "temp"), USERPROFILE=str(root / "profile"),
                          D2R_GATE_HOST="gate.invalid", D2R_GATE_PROFILE=str(root / "private account"),
                          D2R_GPU_RUN_PY=str(root / "shared/gpu_run.py"), D2R_RELEASE_SAVES=str(root / "saves"),
                          D2R_GAME=str(root / "game"))
            masks = {"::add-mask::" + value.replace("%", "%25") for value in inputs.values()}
            masks |= {line.replace("\\", "/") for line in masks}
            env = dict(os.environ, **inputs)
            for job, success in (("gate-1-2", True), ("gate-1-2", False), ("invalid|path", False)):
                env["JOB_DIR"] = job
                run = subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy",
                                      "RemoteSigned", "-File", reserve], env=env, cwd=root, capture_output=True, text=True)
                self.assertEqual(run.returncode == 0, success)
                self.assertTrue((root / "gate-1-2").is_dir())
                # Actions consumes these commands. No directory listing or exception record may follow.
                self.assertEqual(set(run.stdout.splitlines()), masks)
                self.assertEqual(run.stderr.strip(), "" if success else "Could not reserve a clean gate workspace.")

    @unittest.skipUnless(sys.platform == "win32", "requires Windows PowerShell")
    def test_gate_wrapper(self):
        # A stub in a separate layout is the only Python entry point the wrapper can see.
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "private gate workspace"
            shared = Path(temp) / "private shared helpers"
            wrapper = root / "d2r-client/tools/ci/gate_release.ps1"
            for directory in shared, wrapper.parent:
                directory.mkdir(parents=True)
            helpers = {"gpu_run.py": b"import gpu_lock\n", "gpu_lock.py": b"LOCK = 1\n"}
            for name, data in helpers.items():
                (shared / name).write_bytes(data)
            reviewed = "".join(f"{hashlib.sha256(data).hexdigest()}  {name}\n" for name, data in helpers.items())
            wrapper.write_bytes((CI / wrapper.name).read_bytes())
            wrapper.with_suffix(".py").write_text(
                "import os, sys\n"
                "assert sys.argv[1:] == [os.getcwd()] and sys.flags.isolated and sys.flags.utf8_mode\n"
                "assert os.environ['D2R_RELEASE_SAVES'] == 'runner%local'\n"
                f"assert os.environ['SERVER_MEMBERS_SHA256'] == {MEMBERS_SHA256!r}\n"
                "print('mock gate')\n"
                "if int(os.environ['MOCK_EXIT']): print(os.getcwd(), file=sys.stderr)\n"
                "sys.exit(int(os.environ['MOCK_EXIT']))\n", encoding="ascii")

            def invoke(reached=False, code="0", **overrides):
                env = {k: v for k, v in os.environ.items() if not k.startswith("D2R_")}
                env.update(SERVER, GITHUB_ACTIONS="true", D2R_GPU_RUN_PY=str(shared / "gpu_run.py"),
                           GPU_HELPERS_SHA256=reviewed, SERVER_MEMBERS_SHA256=MEMBERS_SHA256,
                           D2R_RELEASE_SAVES="runner%local", MOCK_EXIT=code)
                env.update(overrides)
                before = {p.name: p.read_bytes() for p in shared.iterdir()}
                run = subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive",
                                      "-ExecutionPolicy", "RemoteSigned", "-File", wrapper],
                                     env=env, cwd=root, capture_output=True, text=True)
                self.assertEqual(run.returncode == 0, reached and code == "0", run.stderr)
                self.assertEqual(run.stdout.strip(), "mock gate" if reached else "")
                if not reached:
                    self.assertEqual(run.stderr.strip(),
                                     "Gate preflight failed. Check release inputs and the shared GPU helpers.")
                self.assertNotIn("private", run.stderr)
                self.assertNotIn(str(temp), run.stderr)
                self.assertEqual({p.name: p.read_bytes() for p in shared.iterdir()}, before)

            invoke(reached=True)
            invoke(reached=True, code="1")
            invoke(reached=True, GPU_HELPERS_SHA256=reviewed.replace("\n", "\r\n") + "\n")
            for key in SERVER:
                with self.subTest(missing=key):
                    invoke(**{key: ""})
            for bad in "", MEMBERS_SHA256[:-1], "g" * 64, MEMBERS_SHA256.upper(), MEMBERS_SHA256 + "\n":
                with self.subTest(members=bad):
                    invoke(SERVER_MEMBERS_SHA256=bad)
            invoke(D2R_GPU_RUN_PY="")
            invoke(D2R_GPU_LOCK_DIR=str(root))
            invoke(D2R_GPU_RUN_PY=str(shared / "gpu_lock.py"))
            only_lock = reviewed.splitlines()[1] + "\n"
            for bad in ("", only_lock, reviewed + reviewed.splitlines()[0], reviewed.upper(),
                        reviewed.replace("  gpu_lock.py", "  ../gpu_lock.py"), reviewed + "0" * 64 + "  missing.py\n"):
                with self.subTest(reviewed=bad):
                    invoke(GPU_HELPERS_SHA256=bad)
            for name in helpers:
                with self.subTest(helper=name):
                    helper = shared / name
                    original = helper.read_bytes()
                    helper.write_bytes(original + b"\n")
                    invoke()
                    helper.unlink()
                    invoke()
                    helper.write_bytes(original)

    @unittest.skipUnless(sys.platform == "win32", "requires Windows PowerShell")
    def test_publish_with_mocked_github(self):
        # Exercise the write-enabled job without GitHub credentials, HTTP or gh.
        body = textwrap.dedent(PUBLISH.split("run: |\n")[1])
        harness = r"""
        $ErrorActionPreference = 'Stop'
        $env:VERSION = '1.2.3-rc.1+build.03'
        $env:GITHUB_REF_NAME = 'v' + $env:VERSION
        $env:GITHUB_SHA = 'a' * 40
        $env:GITHUB_API_URL = 'https://example.invalid'
        $env:GH_REPO = 'test/test'
        $env:GH_TOKEN = 'fake'
        New-Item -ItemType Directory dist | Out-Null
        $name = "d2r-client-$env:VERSION-windows-x64.zip"
        Set-Content -LiteralPath "dist/$name" -Value 'fixture' -Encoding Ascii
        $sha = (Get-FileHash -LiteralPath "dist/$name").Hash
        Set-Content -LiteralPath "dist/$name.sha256" -Value "$sha  $name" -Encoding Ascii
        function gh {
            if ($args[1] -ne 'create' -or '--verify-tag' -notin $args -or '--prerelease' -notin $args) {
                throw 'unexpected gh arguments'
            }
            $script:creates++
            $global:LASTEXITCODE = 0
        }
        function Invoke-RestMethod($Uri, $Headers, [switch]$SkipHttpErrorCheck, $StatusCodeVariable) {
            if ($Uri -like '*/git/ref/tags/*') {
                return @{object=@{type='commit'; sha=$env:GITHUB_SHA}}
            }
            if ($Uri -notlike '*/releases/tags/*') { throw 'unexpected API request' }
            if ($SkipHttpErrorCheck) {
                Set-Variable -Scope 1 -Name $StatusCodeVariable -Value $code
                if ($code -eq 404) { return }
            }
            $assets = foreach ($file in Get-ChildItem dist) {
                @{name=$file.Name; state='uploaded'; digest='sha256:' + (Get-FileHash $file.FullName).Hash}
            }
            if ($bad) { $assets[0][$bad] = 'wrong' }
            return @{tag_name=$env:GITHUB_REF_NAME; draft=$false; assets=$assets}
        }
        $publish = {
        """ + body + r"""
        }
        foreach ($code in 200,404) {
            foreach ($bad in '', 'name', 'state', 'digest') {
                $script:creates = 0
                try {
                    & $publish
                    if ($bad) { throw 'accepted invalid asset' }
                } catch {
                    if (-not $bad -or $_.Exception.Message -ne 'Published assets do not match the gated release') {
                        throw
                    }
                }
                if ($script:creates -ne [int]($code -eq 404)) { throw 'unexpected release creation count' }
            }
        }
        exit 0
        """
        with tempfile.TemporaryDirectory() as temp:
            result = subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", harness],
                                    cwd=temp, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


class ClientStageTests(unittest.TestCase):
    def setUp(self):
        # Reuse the reviewed synthetic licences, pinned DXC and PE fixtures.
        case = fixtures.InventoryTests("test_runtime_handoff")
        self.addCleanup(case.doCleanups)
        pe = fixtures.pe
        client = pe("d2r-client.exe").ljust(64 + 24 + 72, b"\0")
        client += fixtures.ci.gate.CLIENT_STACK_RESERVE.to_bytes(8, "little") + bytes(8)
        with patch.object(fixtures, "pe", lambda name: client if name == "d2r-client.exe" else pe(name)):
            case.setUp()
        case.server.rename(case.root / "unused")
        self.case = case
        self.env = dict(GITHUB_EVENT_NAME="push", GITHUB_SHA=case.sources["d2r-client"], VERSION="0.0.1", GITHUB_REF_NAME="v0.0.1",
                        GITHUB_RUN_ID="42", GITHUB_RUN_ATTEMPT="2", GATEWAY_SHA256=case.env["GATEWAY_SHA256"])

    def stage(self):
        with contextlib.chdir(self.case.root), patch.dict(os.environ, self.env, clear=True), \
                patch.object(sys, "path", sys.path.copy()):
            exec(embedded("windows-build.ps1"), {})

    def test_client_inventory_and_provenance(self):
        case = self.case
        self.stage()
        hashes = {p.relative_to(case.base).as_posix(): fixtures.pl.sha(p.read_bytes())
                  for p in case.base.rglob("*") if p.is_file() and p != case.build}
        revisions = case.sources | {"d2-gateway": fixtures.GATEWAY_REV}
        self.assertEqual(json.loads(case.build.read_bytes()), dict(job="42", attempt="2", version="0.0.1",
                                                                  revisions=revisions, sha256=hashes))
        with self.assertRaises(SystemExit):
            self.stage()

    def test_retry_inventory_uses_tagged_sources(self):
        sha = self.case.sources["d2r-client"]
        self.env.update(GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_REF_NAME="main", GITHUB_SHA="9" * 40,
                        CLIENT_TAG="v0.0.1", CLIENT_SHA=sha)
        for bad in (dict(CLIENT_SHA="9" * 40), dict(VERSION="0.0.2")):
            with patch.dict(self.env, bad), self.assertRaises(SystemExit):
                self.stage()
        self.stage()
        record = json.loads(self.case.build.read_bytes())
        self.assertEqual(record["client_tag"], "v0.0.1")
        self.assertEqual(record["workflow_sha"], "9" * 40)
        self.assertEqual(record["revisions"]["d2r-client"], sha)

    def test_reject_changed_client_inputs(self):
        ci, case = fixtures.ci, self.case
        for name in ("runtime/Play.cmd", "runtime/dxcompiler.dll", "runtime/d2-gateway.exe", "runtime/gateway-NOTICE.md",
                     "runtime/LocalRealm.ps1", f"{ci.RELEASE}/d2r-realm.exe",
                     f"{ci.RELEASE}/d2r-client.exe", f"{ci.RELEASE}/dxbc-shader-translator.exe"):
            path = case.base / name
            original = path.read_bytes()
            with self.subTest(name=name), self.assertRaises(SystemExit):
                path.write_bytes(original + b"changed")
                self.stage()
            path.write_bytes(original)
        for name, old in (("README.txt", b"distributed under AGPL"),
                          ("dxbc-shader-translator/GPL-SOURCE.txt", b"Source repository"),
                          ("crates/d2r-client.exe.txt", b"MIT")):
            with self.subTest(name=name), fixtures.rehashed(case.client, fixtures.pl, "licenses/" + name, old, b"wrong"), \
                    self.assertRaises(SystemExit):
                self.stage()
        with patch.dict(self.env, GITHUB_SHA="0" * 40), self.assertRaises(SystemExit):
            self.stage()
        case.server.mkdir()
        with self.assertRaises(SystemExit):
            self.stage()
        self.assertFalse(case.build.exists())


if __name__ == "__main__":
    unittest.main()
