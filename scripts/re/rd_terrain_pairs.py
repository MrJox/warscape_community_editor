r"""The terrain draws of a RenderDoc capture (Attila's engine: every draw whose vertex shader reads `vs_height_map_cb`): each draw's
vertex shader constants (every variable of every block, dump.txt) and pairs of a vertex's input POSITION (its vertex buffer, decoded by
its format) and the world position the shader writes (`TEXCOORD0` of the vs30_geom family), to pairs.csv (event, instance, vertex,
in x, y, z, w, out x, y, z). Pairs a draw's mesh with where the game puts it (its world transform, measured).

    rd_hidden.ps1 -Script scripts/re/rd_terrain_pairs.py -Env 'RD_CAPTURE=<rdc>','RD_OUT=<folder>'

RD_MAX (default 4000): at most that many indices a draw (evenly spread over its index range).
"""
import os
import struct
import traceback

import renderdoc as rd

D = os.environ["RD_OUT"]
MAX = int(os.environ.get("RD_MAX", "4000"))
log = open(os.path.join(D, "dump.txt"), "w")
pairs = open(os.path.join(D, "pairs.csv"), "w")


def p(*a):
    log.write(" ".join(str(x) for x in a) + "\n")
    log.flush()


def half(h):
    return struct.unpack("<e", struct.pack("<H", h))[0]


def decode(fmt, raw, off):
    """The components of an attribute as floats (halfs, floats, unorm / snorm 8 and 16 bits)."""
    n, w = fmt.compCount, fmt.compByteWidth
    out = []
    for i in range(n):
        o = off + i * w
        t = fmt.compType
        if w == 2 and t == rd.CompType.Float:
            out.append(half(struct.unpack_from("<H", raw, o)[0]))
        elif w == 4 and t == rd.CompType.Float:
            out.append(struct.unpack_from("<f", raw, o)[0])
        elif w == 2 and t == rd.CompType.UNorm:
            out.append(struct.unpack_from("<H", raw, o)[0] / 65535.0)
        elif w == 2 and t == rd.CompType.SNorm:
            out.append(max(-1.0, struct.unpack_from("<h", raw, o)[0] / 32767.0))
        elif w == 1 and t == rd.CompType.UNorm:
            out.append(raw[o] / 255.0)
        else:
            out.append(float("nan"))
    return out


try:
    cap = rd.OpenCaptureFile()
    cap.OpenFile(os.environ["RD_CAPTURE"], "", None)
    st, ctl = cap.OpenCapture(rd.ReplayOptions(), None)
    draws = []

    def walk(acts):
        for a in acts:
            if a.flags & rd.ActionFlags.Drawcall:
                draws.append(a)
            walk(a.children)

    walk(ctl.GetRootActions())
    for a in draws:
        ctl.SetFrameEvent(a.eventId, True)
        s = ctl.GetPipelineState()
        vs = s.GetShaderReflection(rd.ShaderStage.Vertex)
        if vs is None or "vs_height_map_cb" not in [c.name for c in vs.constantBlocks]:
            continue
        p("== event", a.eventId, "vs", vs.entryPoint, "indices", a.numIndices, "instances", a.numInstances, "base vertex", a.baseVertex,
          "index offset", a.indexOffset, "name", a.customName)
        for ci, cb in enumerate(vs.constantBlocks):
            d = s.GetConstantBlock(rd.ShaderStage.Vertex, ci, 0).descriptor
            data = ctl.GetBufferData(d.resource, d.byteOffset, d.byteSize)
            for v in cb.variables:
                n = max(1, v.type.rows * v.type.columns)
                o = v.byteOffset
                if o + 4 * n <= len(data):
                    p("   ", cb.name, v.name, ["%.7g" % x for x in struct.unpack_from("<%df" % n, data, o)])
        # The input POSITION: its attribute, buffer and stride.
        attrs = s.GetVertexInputs()
        vbs = s.GetVBuffers()
        pos = next((x for x in attrs if x.name.upper().startswith("POSITION") and x.name[-1:] in ("N", "0")), None)
        if pos is None:
            pos = next((x for x in attrs if x.name.upper().startswith("POSITION")), None)
        p("  inputs", [(x.name, x.format.Name(), x.vertexBuffer, x.byteOffset, x.perInstance) for x in attrs])
        if pos is None:
            continue
        vb = vbs[pos.vertexBuffer]
        p("  position buffer", vb.resourceId, "offset", vb.byteOffset, "stride", vb.byteStride)
        vraw = ctl.GetBufferData(vb.resourceId, vb.byteOffset, 0)
        ib = s.GetIBuffer()
        iraw = ctl.GetBufferData(ib.resourceId, ib.byteOffset, 0)
        isz = ib.byteStride or 2
        sig = vs.outputSignature
        offs, at = {}, 0
        for o in sig:
            offs[(o.semanticName.upper(), o.semanticIndex)] = at
            at += 4 * o.compCount
        t0 = offs.get(("TEXCOORD", 0))
        if t0 is None:
            continue
        for inst in range(max(1, a.numInstances)):
            m = ctl.GetPostVSData(inst, 0, rd.MeshDataStage.VSOut)
            if m.vertexResourceId == rd.ResourceId.Null() or m.vertexByteStride == 0:
                continue
            oraw = ctl.GetBufferData(m.vertexResourceId, m.vertexByteOffset, 0)
            oidx = ctl.GetBufferData(m.indexResourceId, m.indexByteOffset, 0) if m.indexResourceId != rd.ResourceId.Null() else None
            osz = m.indexByteStride or 4
            step = max(1, a.numIndices // MAX)
            for k in range(0, a.numIndices, step):
                o = (a.indexOffset + k) * isz
                if o + isz > len(iraw):
                    break
                vi = struct.unpack_from("<H" if isz == 2 else "<I", iraw, o)[0] + a.baseVertex
                if oidx is not None:
                    ok = k * osz
                    if ok + osz > len(oidx):
                        break
                    slot = struct.unpack_from("<H" if osz == 2 else "<I", oidx, ok)[0]
                else:
                    slot = k
                so = slot * m.vertexByteStride + t0
                vo = vi * vb.byteStride + pos.byteOffset
                if so + 12 > len(oraw) or vo + 8 > len(vraw):
                    continue
                inp = decode(pos.format, vraw, vo)
                out = struct.unpack_from("<3f", oraw, so)
                pairs.write("%d,%d,%d,%s,%.4f,%.4f,%.4f\n" % (a.eventId, inst, vi, ",".join("%.4f" % c for c in (inp + [0, 0, 0, 0])[:4]),
                                                               *out))
    ctl.Shutdown()
    cap.Shutdown()
except Exception:
    p(traceback.format_exc())
log.close()
pairs.close()
os._exit(0)
