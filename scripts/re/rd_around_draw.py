r"""Dumps the first colour target of the draws with a given index count (RD_INDICES), as it is just before the first of them and just
after the last, as raw files (`<RD_OUT>_before.raw`, `<RD_OUT>_after.raw`, and `<RD_OUT>.txt`: the events, size and format). For a
pass drawn the same way in the game's frame and the editor's (the shroud plane: 390150 indices) without reading the whole frame.
Runs inside RenderDoc's python, through the hidden wrapper:

    rd_hidden.ps1 -Script scripts/re/rd_around_draw.py -Env 'RD_CAPTURE=<rdc>','RD_INDICES=390150','RD_OUT=<path prefix>'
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
    out = os.environ["RD_OUT"]
    if not hits:
        open(out + ".txt", "w").write("no draw with %d indices\n" % want)
        return
    first, last = hits[0], hits[-1]
    target = first.outputs[0]
    prev = max(a.eventId for a in acts if a.eventId < first.eventId)
    tex = next(t for t in ctl.GetTextures() if t.resourceId == target)
    for name, ev in (("before", prev), ("after", last.eventId)):
        ctl.SetFrameEvent(ev, True)
        data = ctl.GetTextureData(target, rd.Subresource(0, 0, 0))
        open("%s_%s.raw" % (out, name), "wb").write(bytes(data))
    open(out + ".txt", "w").write(
        "draws %s; before %d after %d; %d x %d %s\n"
        % ([a.eventId for a in hits], prev, last.eventId, tex.width, tex.height, tex.format.Name())
    )
    ctl.Shutdown()
    cap.Shutdown()


main()
