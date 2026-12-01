r"""Finds the tone mapper's draw (the last that binds both `g_hdr_rgb_texture_sampler` and `g_black_and_white_points_sampler`:
hdr_tone_mapper ps_basic_tone_mapper) and dumps what it reads: the HDR scene and the black and white points as raw files
`<RD_OUT>_hdr.raw`, `<RD_OUT>_bw.raw`, with `<RD_OUT>.txt` (the event, each texture's size and format). Looks at the last RD_TAIL draws
only (default 4000: an editor frame has tens of thousands). Runs inside RenderDoc's python, through the hidden wrapper:

    rd_hidden.ps1 -Script scripts/re/rd_tonemap_inputs.py -Env 'RD_CAPTURE=<rdc>','RD_OUT=<path prefix>'
"""
import os

import renderdoc as rd

# RD_NAMES (name=suffix,...): another draw's inputs, the last draw binding all of them (the light pass: its G-buffer channels).
WANT = dict(
    kv.split("=")
    for kv in os.environ.get("RD_NAMES", "g_hdr_rgb_texture_sampler=hdr,g_black_and_white_points_sampler=bw").split(",")
)


def flatten(actions, out):
    for a in actions:
        out.append(a)
        flatten(a.children, out)


def bound_textures(ctl):
    """The pixel shader's bound read-only resources by their reflection names."""
    s = ctl.GetPipelineState()
    refl = s.GetShaderReflection(rd.ShaderStage.Pixel)
    if refl is None:
        return {}
    out = {}
    for r in s.GetReadOnlyResources(rd.ShaderStage.Pixel):
        idx = r.access.index
        if idx < len(refl.readOnlyResources):
            out[refl.readOnlyResources[idx].name] = r.descriptor.resource
    return out


def main():
    cap = rd.OpenCaptureFile()
    cap.OpenFile(os.environ["RD_CAPTURE"], "", None)
    st, ctl = cap.OpenCapture(rd.ReplayOptions(), None)
    acts = []
    flatten(ctl.GetRootActions(), acts)
    draws = [a for a in acts if a.flags & rd.ActionFlags.Drawcall][-int(os.environ.get("RD_TAIL", "4000")):]
    out = os.environ["RD_OUT"]
    found = None
    for a in reversed(draws):
        ctl.SetFrameEvent(a.eventId, True)
        bound = bound_textures(ctl)
        if all(n in bound for n in WANT):
            found = (a, bound)
            break
    if found is None:
        with open(out + ".txt", "w") as f:
            f.write("no tone mapper draw\n")
        return
    a, bound = found
    lines = ["event %d" % a.eventId]
    for name, suffix in WANT.items():
        rid = bound[name]
        tex = next(t for t in ctl.GetTextures() if t.resourceId == rid)
        data = ctl.GetTextureData(rid, rd.Subresource(0, 0, 0))
        with open("%s_%s.raw" % (out, suffix), "wb") as f:
            f.write(bytes(data))
        lines.append("%s: %d x %d %s" % (name, tex.width, tex.height, tex.format.Name()))
    with open(out + ".txt", "w") as f:
        f.write("\n".join(lines) + "\n")
    ctl.Shutdown()
    cap.Shutdown()


main()
