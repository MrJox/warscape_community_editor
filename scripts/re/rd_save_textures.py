r"""Saves textures of a RenderDoc capture as PNG (decompressed, top mip, as they are at an event): RD_RESOURCES (comma-separated resource
ids, as `rd_campaign_frame.py`'s csv files give them) to `<RD_OUT>_<id>.png`. Runs inside RenderDoc's python, through the hidden wrapper:

    rd_hidden.ps1 -Script scripts/re/rd_save_textures.py -Env 'RD_CAPTURE=<rdc>','RD_EVENT=8623','RD_RESOURCES=11486,8647','RD_OUT=<prefix>'
"""
import os

import renderdoc as rd


def main():
    cap = rd.OpenCaptureFile()
    cap.OpenFile(os.environ["RD_CAPTURE"], "", None)
    st, ctl = cap.OpenCapture(rd.ReplayOptions(), None)
    ctl.SetFrameEvent(int(os.environ["RD_EVENT"]), True)
    by_id = {int(t.resourceId): t for t in ctl.GetTextures()}
    for r in os.environ["RD_RESOURCES"].split(","):
        t = by_id.get(int(r))
        if t is None:
            continue
        s = rd.TextureSave()
        s.resourceId = t.resourceId
        s.destType = rd.FileType.PNG
        s.mip = 0
        s.alpha = rd.AlphaMapping.Preserve
        ctl.SaveTexture(s, "%s_%s.png" % (os.environ["RD_OUT"], r))
    ctl.Shutdown()
    cap.Shutdown()


main()
