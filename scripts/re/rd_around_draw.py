r"""Dumps the first colour target of the draws with a given index count (RD_INDICES), as it is just before the first of them and just
after the last, as raw files (`<RD_OUT>_before.raw`, `<RD_OUT>_after.raw`, and `<RD_OUT>.txt`: the events, size and format). For a
pass drawn the same way in the game's frame and the editor's (the shroud plane: 390150 indices) without reading the whole frame.
Runs inside RenderDoc's python, through the hidden wrapper:

    rd_hidden.ps1 -Script scripts/re/rd_around_draw.py -Env 'RD_CAPTURE=<rdc>','RD_INDICES=390150','RD_OUT=<path prefix>'

RD_CB=<constant buffer>: only draws whose pixel shader has it. RD_TARGETS=all: every colour target of the first draw (`<RD_OUT>_before<k>.raw`, `_after<k>.raw`), the txt a line a target.
"""
import os

import renderdoc as rd


def flatten(actions, out):
    for a in actions:
        out.append(a)
        flatten(a.children, out)


def main():
    cap = rd.OpenCaptureFile()
    cap.OpenFile(os.environ["RD_CAPTURE"], "", None)
    st, ctl = cap.OpenCapture(rd.ReplayOptions(), None)
    acts = []
    flatten(ctl.GetRootActions(), acts)
    want = int(os.environ["RD_INDICES"])
    hits = [a for a in acts if (a.flags & rd.ActionFlags.Drawcall) and a.numIndices == want]
    # RD_CB: only the draws whose pixel shader has that constant buffer (`projected_decal_PS`: the decal pass's boxes).
    cb = os.environ.get("RD_CB")
    if cb:
        keep = []
        for a in hits:
            ctl.SetFrameEvent(a.eventId, False)
            refl = ctl.GetPipelineState().GetShaderReflection(rd.ShaderStage.Pixel)
            if refl is not None and any(b.name == cb for b in refl.constantBlocks):
                keep.append(a)
        hits = keep
    out = os.environ["RD_OUT"]
    if not hits:
        open(out + ".txt", "w").write("no draw with %d indices\n" % want)
        return
    first, last = hits[0], hits[-1]
    # RD_TARGETS=all: every colour target the first draw writes (`<RD_OUT>_before<k>.raw`...), else its first.
    every = os.environ.get("RD_TARGETS") == "all"
    known = {t.resourceId: t for t in ctl.GetTextures()}
    targets = [t for t in first.outputs if t in known] if every else [first.outputs[0]]
    prev = max(a.eventId for a in acts if a.eventId < first.eventId)
    lines = ["draws %s; before %d after %d" % ([a.eventId for a in hits][:50], prev, last.eventId)]
    for k, target in enumerate(targets):
        tex = known[target]
        for name, ev in (("before", prev), ("after", last.eventId)):
            ctl.SetFrameEvent(ev, True)
            data = ctl.GetTextureData(target, rd.Subresource(0, 0, 0))
            open("%s_%s%s.raw" % (out, name, k if every else ""), "wb").write(bytes(data))
        lines.append("target %d: %d x %d %s" % (k, tex.width, tex.height, tex.format.Name()))
    open(out + ".txt", "w").write("\n".join(lines) + "\n")
    ctl.Shutdown()
    cap.Shutdown()


main()
