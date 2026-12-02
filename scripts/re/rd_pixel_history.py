r"""The draws that wrote some pixels of a target (RenderDoc's pixel history): for each pixel of RD_PIXELS (`x,y;x,y;...`) of the
resource RD_TARGET (a resource id, as `targets.json` gives them: the G-buffer's depth, a colour target), every event that touched it
with whether it passed, and the event's shaders and pixel-shader textures (by name). One line of JSON a pixel to RD_OUT. Runs inside
RenderDoc's python, through the hidden wrapper:

    rd_hidden.ps1 -Script scripts/re/rd_pixel_history.py -Env 'RD_CAPTURE=<rdc>','RD_TARGET=3982','RD_PIXELS=1350,450;1400,400','RD_OUT=<file>'
"""
import json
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
    want = int(os.environ["RD_TARGET"])
    tex = next(t for t in ctl.GetTextures() if int(t.resourceId) == want)
    acts = {a.eventId: a for a in flatten_all(ctl)}
    names = {int(r.resourceId): r.name for r in ctl.GetResources()}
    out = open(os.environ["RD_OUT"], "w")
    described = {}
    for p in os.environ["RD_PIXELS"].split(";"):
        x, y = (int(v) for v in p.split(","))
        mods = ctl.PixelHistory(tex.resourceId, x, y, rd.Subresource(0, 0, 0), rd.CompType.Typeless)
        events = []
        for m in mods:
            ev = m.eventId
            if ev not in described:
                described[ev] = describe(ctl, ev, acts.get(ev), names)
            events.append({"event": ev, "passed": m.Passed(), "depth": m.postMod.depth, **described[ev]})
        out.write(json.dumps({"pixel": [x, y], "events": events}) + "\n")
    out.close()
    ctl.Shutdown()
    cap.Shutdown()


def flatten_all(ctl):
    acts = []
    flatten(ctl.GetRootActions(), acts)
    return acts


def describe(ctl, ev, action, names):
    ctl.SetFrameEvent(ev, False)
    ps = ctl.GetPipelineState()
    d = {"indices": action.numIndices if action else 0, "instances": action.numInstances if action else 0}
    for stage, key in ((rd.ShaderStage.Vertex, "vs"), (rd.ShaderStage.Pixel, "ps")):
        refl = ps.GetShaderReflection(stage)
        d[key] = refl.debugInfo.files[0].filename if refl is not None and refl.debugInfo.files else str(ps.GetShader(stage))
        d[key + "_entry"] = ps.GetShaderEntryPoint(stage)
    try:
        tex = []
        for b in ps.GetReadOnlyResources(rd.ShaderStage.Pixel):
            # RenderDoc 1.3x: a UsedDescriptor (`.descriptor.resource`); older: a binding with `.resources`.
            rs = [b.descriptor.resource] if hasattr(b, "descriptor") else [r.resourceId for r in b.resources]
            for r in rs:
                rid = int(r)
                if rid:
                    tex.append(names.get(rid, str(rid)))
        d["ps_textures"] = tex
    except Exception as e:  # noqa: BLE001 - the API differs between RenderDoc versions
        d["ps_textures"] = "?" + str(e)
    return d


main()
