r"""Every draw's vertex inputs over an event range (RD_FIRST .. RD_LAST): a line of JSON a draw to RD_OUT with its index count, the
input layout (name, format, buffer, offset) and each vertex its indices reach, decoded as floats (or ints) per attribute. For draws whose
geometry is the data (the campaign borders and trade routes: their curves' control points and parameters ride in the vertices). Runs
inside RenderDoc's python, through the hidden wrapper:

    rd_hidden.ps1 -Script scripts/re/rd_draw_vertices.py -Env 'RD_CAPTURE=<rdc>','RD_FIRST=5722','RD_LAST=5836','RD_OUT=<file>'

RD_MAX (default 64): at most that many vertices a draw (the lowest indices it uses).
"""
import json
import os
import struct

import renderdoc as rd


def flatten(actions, out):
    for a in actions:
        out.append(a)
        flatten(a.children, out)


def decode(fmt, raw):
    n = fmt.compCount
    w = fmt.compByteWidth
    if fmt.compType == rd.CompType.Float and w == 4:
        return list(struct.unpack("<%df" % n, raw[: 4 * n]))
    if fmt.compType == rd.CompType.Float and w == 2:
        return [round(float(x), 5) for x in struct.unpack("<%de" % n, raw[: 2 * n])]
    code = {1: "B", 2: "H", 4: "I"}[w]
    if fmt.compType in (rd.CompType.SInt, rd.CompType.SNorm):
        code = code.lower()
    vals = list(struct.unpack("<%d%s" % (n, code), raw[: w * n]))
    if fmt.compType == rd.CompType.UNorm:
        return [round(v / float((1 << (8 * w)) - 1), 5) for v in vals]
    if fmt.compType == rd.CompType.SNorm:
        return [round(max(v / float((1 << (8 * w - 1)) - 1), -1.0), 5) for v in vals]
    return vals


def main():
    cap = rd.OpenCaptureFile()
    cap.OpenFile(os.environ["RD_CAPTURE"], "", None)
    st, ctl = cap.OpenCapture(rd.ReplayOptions(), None)
    acts = []
    flatten(ctl.GetRootActions(), acts)
    first, last = int(os.environ["RD_FIRST"]), int(os.environ["RD_LAST"])
    most = int(os.environ.get("RD_MAX", "64"))
    with open(os.environ["RD_OUT"], "w") as f:
        for a in acts:
            if not (a.flags & rd.ActionFlags.Drawcall) or not first <= a.eventId <= last:
                continue
            ctl.SetFrameEvent(a.eventId, False)
            s = ctl.GetPipelineState()
            ib = s.GetIBuffer()
            vbs = s.GetVBuffers()
            attrs = s.GetVertexInputs()
            # The indices the draw reads.
            if a.flags & rd.ActionFlags.Indexed and ib.resourceId != rd.ResourceId.Null():
                width = ib.byteStride or 2
                raw = ctl.GetBufferData(ib.resourceId, ib.byteOffset + a.indexOffset * width, a.numIndices * width)
                idx = struct.unpack("<%d%s" % (a.numIndices, "H" if width == 2 else "I"), bytes(raw))
                used = sorted(set(i + a.baseVertex for i in idx))
            else:
                used = list(range(a.vertexOffset, a.vertexOffset + a.numIndices))
            used = used[:most]
            layout = []
            verts = []
            for at in attrs:
                if not at.used:
                    continue
                layout.append({"name": at.name, "fmt": at.format.Name(), "slot": at.vertexBuffer, "offset": at.byteOffset})
            for v in used:
                row = {}
                for at in attrs:
                    if not at.used:
                        continue
                    vb = vbs[at.vertexBuffer]
                    off = vb.byteOffset + v * vb.byteStride + at.byteOffset
                    raw = bytes(ctl.GetBufferData(vb.resourceId, off, at.format.compCount * at.format.compByteWidth))
                    row[at.name] = decode(at.format, raw)
                verts.append(row)
            f.write(json.dumps({"event": a.eventId, "indices": a.numIndices, "layout": layout, "vertices": used, "v": verts}) + "\n")
    ctl.Shutdown()
    cap.Shutdown()


main()
