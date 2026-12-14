"""CPU tests for the 64 MB client stack checks: the gate and the packager check the client's stack reserve, and for a
client built before build.rs linked 64 MB the packaged client may differ from the
staged build only by `editbin /STACK:67108864` (SizeOfStackReserve set to 64 MB, CheckSum recomputed).

    python -I scripts/test_package_stack_edit.py [BUILT_EXE PACKAGED_EXE]

With two exe paths the real pair is checked too (it must pass).
"""
import importlib.util
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
fails = []


def load(name):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def check(name, got, want):
    ok = got == want
    print(("ok   " if ok else "FAIL ") + f"{name}: {got!r}" + ("" if ok else f" (want {want!r})"))
    if not ok:
        fails.append(name)


pp = load("package_playtest")


def pe(reserve, commit=0x1000, checksum=0, plus=True, size=0x400):
    """A minimal PE image: MZ header, e_lfanew 0x80, PE signature, COFF header, optional header, filler."""
    b = bytearray(size)
    b[0:2] = b"MZ"
    b[0x3C:0x40] = (0x80).to_bytes(4, "little")
    b[0x80:0x84] = b"PE\0\0"
    opt = 0x80 + 24
    b[opt:opt + 2] = (0x20B if plus else 0x10B).to_bytes(2, "little")
    b[opt + 64:opt + 68] = checksum.to_bytes(4, "little")
    w = 8 if plus else 4
    b[opt + 72:opt + 72 + w] = reserve.to_bytes(w, "little")
    b[opt + 72 + w:opt + 72 + 2 * w] = commit.to_bytes(w, "little")
    for i in range(0x200, size):
        b[i] = i * 7 & 0xFF
    return bytes(b)


MB16, MB64 = 16 * 1024 * 1024, 0x4000000
for plus in (True, False):
    tag = "pe32+" if plus else "pe32"
    built = pe(MB16, checksum=0, plus=plus)
    edited = pe(MB64, checksum=0x1234ABCD, plus=plus)
    ok, info = pp.stack_edit_check(built, edited)
    check(f"{tag} only the stack reserve (and CheckSum) changed -> pass", ok, True)
    if ok:
        check(f"{tag} record stage hash", info["stage_sha256"], pp.sha(built))
        check(f"{tag} record packaged hash", info["packaged_sha256"], pp.sha(edited))
        check(f"{tag} record reserve", info["stack_reserve"], [MB16, MB64])
    other = bytearray(edited)
    other[0x300] ^= 1
    check(f"{tag} one other byte changed -> fail", pp.stack_edit_check(built, bytes(other))[0], False)
    check(f"{tag} stack reserve 32 MB, not 64 MB -> fail", pp.stack_edit_check(built, pe(MB64 // 2, plus=plus))[0], False)
    check(f"{tag} stack commit changed -> fail", pp.stack_edit_check(built, pe(MB64, commit=0x2000, plus=plus))[0], False)
    check(f"{tag} different length -> fail", pp.stack_edit_check(built, edited + b"\0")[0], False)
    check(f"{tag} identical unedited copy (16 MB) -> fail", pp.stack_edit_check(built, built)[0], False)
check("not a PE -> fail", pp.stack_edit_check(b"x" * 0x400, b"x" * 0x400)[0], False)
# The gate and the packager check the client's own stack reserve: build.rs links 64 MB, so editbin is a no-op.
gate = pp.GATE
for plus in (True, False):
    tag = "pe32+" if plus else "pe32"
    check(f"{tag} linked 64 MB -> no stack problem", gate.client_stack_problem(pe(MB64, plus=plus)), None)
    check(f"{tag} linked 16 MB -> stack problem", gate.client_stack_problem(pe(MB16, plus=plus)) is not None, True)
check("not a PE -> stack problem", gate.client_stack_problem(b"x" * 0x400) is not None, True)
check("packager and gate share the reserve", pp.STACK_RESERVE, MB64)
check("PE32 vs PE32+ layouts -> fail", pp.stack_edit_check(pe(MB16, plus=False), pe(MB64, plus=True))[0], False)

if len(sys.argv) == 3:
    built, packaged = (Path(p).read_bytes() for p in sys.argv[1:3])
    ok, info = pp.stack_edit_check(built, packaged)
    print(info)
    check("real built/packaged client pair -> pass", ok, True)

print(f"{len(fails)} failed" if fails else "all passed")
sys.exit(1 if fails else 0)
