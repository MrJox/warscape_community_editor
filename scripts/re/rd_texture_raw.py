r"""Writes one texture of a RenderDoc capture, as it is at an event, to a raw file (its top mip's bytes, rows as the GPU holds them).
Runs inside RenderDoc's python, through the hidden wrapper:

    rd_hidden.ps1 -Script scripts/re/rd_texture_raw.py -Env 'RD_CAPTURE=D:\renderdoc\x.rdc','RD_EVENT=4708','RD_RESOURCE=4187','RD_OUT=<file>'

RD_RESOURCE is the resource id as `rd_campaign_frame.py`'s csv files give it; RD_SLICE (default 0) the array slice or cube face, RD_MIP
(default 0) the mip (`all`: every slice, to `<RD_OUT>.<slice>`). Writes `<RD_OUT>.txt` beside: width, height, format.
"""
import os

import renderdoc as rd


def main():
    cap = rd.OpenCaptureFile()
    cap.OpenFile(os.environ["RD_CAPTURE"], "", None)
    st, ctl = cap.OpenCapture(rd.ReplayOptions(), None)
    ctl.SetFrameEvent(int(os.environ["RD_EVENT"]), True)
    want = int(os.environ["RD_RESOURCE"])
    tex = next(t for t in ctl.GetTextures() if int(t.resourceId) == want)
    mip, s = int(os.environ.get("RD_MIP", "0")), os.environ.get("RD_SLICE", "0")
    out = os.environ["RD_OUT"]
    # `all`: every slice (a cube's six faces), each to `<RD_OUT>.<slice>`.
    slices = range(max(tex.arraysize, 1)) if s == "all" else [int(s)]
    for face in slices:
        data = ctl.GetTextureData(tex.resourceId, rd.Subresource(mip, face, 0))
        with open(out if s != "all" else f"{out}.{face}", "wb") as f:
            f.write(bytes(data))
    with open(out + ".txt", "w") as f:
        f.write(f"{tex.width} {tex.height} {tex.format.Name()} {len(data)}\n")
    ctl.Shutdown()
    cap.Shutdown()


main()
