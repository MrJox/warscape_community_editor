#!/usr/bin/env python3
"""BOB as the reference for the asset importer (docs/plans/asset_import.md): runs it on a scratch kit and keeps what it writes.

    python bob_oracle.py setup   --kit <Assembly Kit> --scratch <folder>
    python bob_oracle.py run     --scratch <folder> --processor Building|Cs2|Texture --out <folder> <raw path or glob>...
    python bob_oracle.py compare <out folder> <out folder>

Paths and globs are relative to the scratch kit's raw_data. `run` empties nothing but the files the last run of the script wrote into
the scratch kit's working_data, starts BOB on a desktop of its own (it never shows a window or takes the focus), waits for it, and copies
the files it wrote to `--out`, with its logs. Windows only; the kit itself is only read. Standard library only.
"""
import argparse
import ctypes
import glob
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
from collections import Counter
from ctypes import wintypes
from xml.sax.saxutils import escape

EXE = "BOB.AssemblyKit.exe"
FOLDERS = ["binaries", "raw_data/Lighting", "raw_data/db", "raw_data/EmpireDesignData", "raw_data/animations", "raw_data/art", "raw_data/VariantMeshes",
           "raw_data/rigidmodels"]

# What CA's kit lacks for its own sources: the rules above the buildings of `global` and the ship.
RULES = {
    "raw_data/art/battle/land/models/architecture/rules.bob":
        "[Building]\n\tTexturePath = RigidModels\\Buildings\\Textures\\\n\tAnimationFPS = 20\n\tanimation_type = building\n"
        "\tAudioMaterial = wood\n\tCapacity = 500\n\tCategory = generic\n\tHitPoints = 500\n\tMultipleBuildings = true\n"
        "\tIncendiaryRadius = 9.0\n",
    "raw_data/art/battle/naval/models/ships/rules.bob":
        "[RigidModelV2]\n\tTargetPath = VariantMeshes\\_VariantModels\\ships\\\n\tTextureFolder = VariantMeshes\\_VariantModels\\ships\\\n"
        "\tTextureSubFolder = textures\n\tAnimationType =\n",
}


def setup(a):
    for f in FOLDERS:
        src, dst = os.path.join(a.kit, f), os.path.join(a.scratch, f)
        subprocess.run(["robocopy", os.path.normpath(src), os.path.normpath(dst), "/E", "/MT:16", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"],
                       stdout=subprocess.DEVNULL, check=False)
    for f in ("raw_data/rules.bob", "working_data/rules.bob"):
        os.makedirs(os.path.dirname(os.path.join(a.scratch, f)), exist_ok=True)
        shutil.copyfile(os.path.join(a.kit, f), os.path.join(a.scratch, f))
    os.makedirs(os.path.join(a.scratch, "retail", "data"), exist_ok=True)
    for f, text in RULES.items():
        p = os.path.join(a.scratch, f)
        if not os.path.exists(p):
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "wb") as h:
                h.write(text.replace("\n", "\r\n").encode("ascii"))
    return 0


class StartupInfo(ctypes.Structure):
    _fields_ = [("cb", wintypes.DWORD), ("lpReserved", wintypes.LPWSTR), ("lpDesktop", wintypes.LPWSTR), ("lpTitle", wintypes.LPWSTR)] + \
        [(n, wintypes.DWORD) for n in ("x", "y", "xs", "ys", "xc", "yc", "fill", "flags")] + \
        [("show", wintypes.WORD), ("cb2", wintypes.WORD), ("r2", ctypes.c_void_p)] + \
        [(n, wintypes.HANDLE) for n in ("i", "o", "e")]


class ProcessInfo(ctypes.Structure):
    _fields_ = [("process", wintypes.HANDLE), ("thread", wintypes.HANDLE), ("pid", wintypes.DWORD), ("tid", wintypes.DWORD)]


def run_hidden(command, cwd, timeout):
    """The exit code of a program run on a desktop of its own; None when it had to be ended."""
    user, kernel = ctypes.WinDLL("user32", use_last_error=True), ctypes.WinDLL("kernel32", use_last_error=True)
    user.CreateDesktopW.restype = wintypes.HANDLE
    user.CreateDesktopW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    user.CloseDesktop.argtypes = [wintypes.HANDLE]
    kernel.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    kernel.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
    kernel.TerminateProcess.argtypes = [wintypes.HANDLE, wintypes.UINT]
    name = f"wce_bob_{os.getpid()}"
    desktop = user.CreateDesktopW(name, None, None, 0, 0x10000000, None)
    if not desktop:
        raise OSError(ctypes.get_last_error(), "CreateDesktop")
    info, made = StartupInfo(), ProcessInfo()
    info.cb, info.lpDesktop = ctypes.sizeof(StartupInfo), name
    line = ctypes.create_unicode_buffer(subprocess.list2cmdline(command))
    if not kernel.CreateProcessW(None, line, None, None, False, 0x08000000, None, ctypes.c_wchar_p(cwd), ctypes.byref(info),
                                 ctypes.byref(made)):
        raise OSError(ctypes.get_last_error(), "CreateProcess")
    ended = kernel.WaitForSingleObject(made.process, int(timeout * 1000)) == 0
    if not ended:
        kernel.TerminateProcess(made.process, 1)
        kernel.WaitForSingleObject(made.process, 5000)
    code = wintypes.DWORD()
    kernel.GetExitCodeProcess(made.process, ctypes.byref(code))
    user.CloseDesktop(desktop)
    return code.value if ended else None


def text_of(path):
    try:
        with open(path, "rb") as f:
            b = f.read()
    except OSError:
        return ""
    return b.decode("utf-16" if b[:2] in (b"\xff\xfe", b"\xfe\xff") else "utf-8", errors="replace")


def stamps(root):
    out = {}
    for d, _, files in os.walk(root):
        for f in files:
            p = os.path.join(d, f)
            s = os.stat(p)
            out[p] = (s.st_mtime_ns, s.st_size)
    return out


def run(a):
    raw, binaries = os.path.join(a.scratch, "raw_data"), os.path.join(a.scratch, "binaries")
    # One BOB per kit (its configuration and logs are the kit's); BOBs of two scratch kits run side by side.
    lock = os.path.join(a.scratch, "bob_oracle.lock")
    try:
        os.close(os.open(lock, os.O_CREAT | os.O_EXCL))
    except FileExistsError:
        sys.exit(f"BOB is running on this kit already ({lock})")
    try:
        return run_locked(a, raw, binaries)
    finally:
        os.remove(lock)


def run_locked(a, raw, binaries):
    files = sorted({os.path.relpath(p, raw).replace("\\", "/") for g in a.files for p in glob.glob(os.path.join(raw, g), recursive=True)
                    if os.path.isfile(p)}, key=str.lower)
    if not files:
        sys.exit("no such raw files")
    folders = sorted({os.path.dirname(f) for f in files})
    entry = lambda tag, items: "".join(f"<{tag}>{escape('<raw>/' + i)}</{tag}>" for i in items)
    config = (f"<bob_configuration><processors><processor>{a.processor}</processor></processors>"
              f"<directories>{entry('directory', [f + '/' for f in folders])}</directories><global_rules/><retail>0</retail>"
              "<silent>1</silent><scan_perforce>0</scan_perforce><merge_for_checkin_mode>3</merge_for_checkin_mode>"
              "<keep_output>1</keep_output><load_asset_graph>0</load_asset_graph><selected_providers/>"
              f"<selected_consumers>{entry('entry', files)}</selected_consumers></bob_configuration>")
    with open(os.path.join(binaries, "BOB", "wce_oracle_configuration.xml"), "w", encoding="utf-8") as f:
        f.write(config)
    for log in ("bob.log", "bob_error.log", "bob_plugin_error.log"):
        if os.path.exists(os.path.join(binaries, log)):
            os.remove(os.path.join(binaries, log))

    watched = [os.path.join(a.scratch, "working_data"), os.path.join(raw, "EmpireDesignData")]
    before = {w: stamps(w) for w in watched}
    started = time.time()
    code = run_hidden([os.path.join(binaries, EXE), "/dont_stop_on_error", "/configuration:wce_oracle", "/offline"], binaries, a.timeout)
    seconds = round(time.time() - started, 1)
    written = [p for w in watched for p, s in stamps(w).items() if before[w].get(p) != s]
    for p in written:
        to = os.path.join(a.out, os.path.relpath(p, a.scratch))
        os.makedirs(os.path.dirname(to), exist_ok=True)
        shutil.copyfile(p, to)
    os.makedirs(a.out, exist_ok=True)
    for log in ("bob.log", "bob_error.log", "bob_plugin_error.log"):
        if os.path.exists(os.path.join(binaries, log)):
            shutil.copyfile(os.path.join(binaries, log), os.path.join(a.out, log))
    selected = re.search(r"(\d+) action\(s\) were selected", text_of(os.path.join(binaries, "bob.log")))
    errors = [l.strip() for l in text_of(os.path.join(binaries, "bob_error.log")).splitlines() if "error" in l.lower()]
    print(json.dumps({"sources": len(files), "actions": selected and int(selected[1]), "exit": code, "seconds": seconds,
                      "written": len(written), "errors": len(errors), "first_errors": errors[:8]}, indent=1))
    return 0 if code == 0 else 1


def meshes(d):
    """(lod, offset, vertex offset, vertex count, index offset, index count, size) of each mesh of an RMV2 version 6 file."""
    for lod in range(struct.unpack_from("<I", d, 8)[0]):
        count, _, _, at, _ = struct.unpack_from("<IIIIf", d, 140 + 20 * lod)
        for _ in range(count):
            size, vo, vc, io, ic = struct.unpack_from("<IIIII", d, at + 4)
            yield lod, at, vo, vc, io, ic, size
            at += size


def without_noise(name, d):
    """The bytes BOB leaves uninitialised, zeroed: two runs over the same input differ in them and nowhere else."""
    if not name.endswith(".rigid_model_v2") or d[:8] != b"RMV2\x06\0\0\0":
        return d
    out = bytearray(d)
    for _, at, vo, *_ in meshes(d):
        out[at + 60:at + 70] = bytes(10)  # after the lighting constants' name
        if vo >= 628 and struct.unpack_from("<H", d, at)[0] != 45:  # the alignment after the material's strings; ropes have no material
            out[at + 626:at + 628] = bytes(2)
    return bytes(out)


def model_differences(x, y):
    """What differs between two RMV2 files, read as a renderer would: the order of vertices and triangles does not count."""
    a, b = list(meshes(x)), list(meshes(y))
    if [m[0] for m in a] != [m[0] for m in b]:
        return [f"{len(a)} / {len(b)} meshes"]
    out = [] if x[:140] == y[:140] else ["file header"]
    for i, (m, n) in enumerate(zip(a, b)):
        def part(d, k, lo, hi):
            return d[k[1] + lo:k[1] + hi]
        if part(x, m, 0, 4) != part(y, n, 0, 4) or part(x, m, 24, m[2]) != part(y, n, 24, n[2]):
            out.append(f"mesh {i}: material")

        def triangles(d, k):
            _, at, vo, vc, io, ic, _ = k
            stride = (io - vo) // max(vc, 1)
            v = [d[at + vo + j * stride:at + vo + (j + 1) * stride] for j in range(vc)]
            t = struct.unpack_from(f"<{ic}H", d, at + io)
            corners = [tuple(v[j] for j in t[j:j + 3]) for j in range(0, ic - 2, 3)]
            return Counter(min(c, c[1:] + c[:1], c[2:] + c[:2]) for c in corners)
        s, t = triangles(x, m), triangles(y, n)
        if s != t:
            out.append(f"mesh {i}: {sum((s - t).values())} of {sum(s.values())} triangles, {m[3]} / {n[3]} vertices")
    return out


def compare(a):
    """One row a kind of file. `same` counts BOB's own noise as equal, `content` models that differ only in the order they are drawn."""
    skip = (".log", ".model_statistics", ".agf")  # by-products: the statistics hold the kit's path, neither is ever packed
    names = [{os.path.relpath(p, r) for p in stamps(r) if not p.endswith(skip)} for r in (a.first, a.second)]
    kinds, differ = {}, 0
    for n in sorted(names[0] | names[1]):
        kind = re.sub(r"^[^.]*", "", os.path.basename(n)) or n.split(os.sep)[-2]
        row = kinds.setdefault(kind, {"same": 0, "content": 0, "differ": 0, "one side": 0, "examples": []})
        if n not in names[0] or n not in names[1]:
            row["one side"] += 1
            row["examples"].append(f"{n}: only in {a.first if n in names[0] else a.second}")
            differ += 1
            continue
        x, y = (without_noise(n, open(os.path.join(r, n), "rb").read()) for r in (a.first, a.second))
        what = [] if x == y else model_differences(x, y) if kind == ".rigid_model_v2" else [f"{len(x)} / {len(y)} bytes"]
        row["same" if x == y else "differ" if what else "content"] += 1
        if what:
            row["examples"].append(f"{n}: {'; '.join(what[:4])}")
            differ += 1
    for kind, r in sorted(kinds.items()):
        print(f"{kind:32} same {r['same']:5}  content {r['content']:4}  differ {r['differ']:4}  one side {r['one side']:4}")
        for e in r["examples"][:a.show]:
            print("    " + e)
    return 1 if differ else 0


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    s = p.add_subparsers(required=True)
    q = s.add_parser("setup"); q.add_argument("--kit", required=True); q.add_argument("--scratch", required=True); q.set_defaults(fn=setup)
    q = s.add_parser("run"); q.add_argument("--scratch", required=True); q.add_argument("--processor", required=True)
    q.add_argument("--out", required=True); q.add_argument("--timeout", type=float, default=900); q.add_argument("files", nargs="+")
    q.set_defaults(fn=run)
    q = s.add_parser("compare"); q.add_argument("first"); q.add_argument("second")
    q.add_argument("--show", type=int, default=5, help="examples a kind"); q.set_defaults(fn=compare)
    a = p.parse_args()
    return a.fn(a)


if __name__ == "__main__":
    sys.exit(main())
