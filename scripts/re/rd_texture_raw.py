r"""Writes one texture of a RenderDoc capture, as it is at an event, to a raw file (its top mip's bytes, rows as the GPU holds them).
Runs inside RenderDoc's python, through the hidden wrapper:

    rd_hidden.ps1 -Script scripts/re/rd_texture_raw.py -Env 'RD_CAPTURE=D:\renderdoc\x.rdc','RD_EVENT=4708','RD_RESOURCE=4187','RD_OUT=<file>'

RD_RESOURCE is the resource id as `rd_campaign_frame.py`'s csv files give it. Writes `<RD_OUT>.txt` beside: width, height, format.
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
    data = ctl.GetTextureData(tex.resourceId, rd.Subresource(0, 0, 0))
    out = os.environ["RD_OUT"]
    with open(out, "wb") as f:
        f.write(bytes(data))
    with open(out + ".txt", "w") as f:
        f.write(f"{tex.width} {tex.height} {tex.format.Name()} {len(data)}\n")
    ctl.Shutdown()
    cap.Shutdown()


main()
