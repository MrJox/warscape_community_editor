r"""Every draw's values of one constant buffer (RD_CB, by name, either stage) over an event range (RD_FIRST .. RD_LAST): a line of JSON
a draw to RD_OUT, with the draw's index count. For the passes the frame reader (`rd_campaign_frame.py`) keeps only the first draw of
(the campaign borders: a colour a draw). Runs inside RenderDoc's python, through the hidden wrapper:

    rd_hidden.ps1 -Script scripts/re/rd_cb_range.py -Env 'RD_CAPTURE=<rdc>','RD_FIRST=5722','RD_LAST=6009','RD_CB=campaign_border_PS','RD_OUT=<file>'
"""
import json
import os

import renderdoc as rd


def var_json(v):
    if len(v.members):
        return {m.name: var_json(m) for m in v.members}
    n = v.rows * v.columns
    if v.type == rd.VarType.SInt:
        return list(v.value.s32v[:n])
    if v.type in (rd.VarType.UInt, rd.VarType.Bool):
        return list(v.value.u32v[:n])
    return [round(float(x), 5) for x in v.value.f32v[:n]]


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
    first, last, want = int(os.environ["RD_FIRST"]), int(os.environ["RD_LAST"]), os.environ["RD_CB"]
    with open(os.environ["RD_OUT"], "w") as f:
        for a in acts:
            if not (a.flags & rd.ActionFlags.Drawcall) or not first <= a.eventId <= last:
                continue
            ctl.SetFrameEvent(a.eventId, False)
            s = ctl.GetPipelineState()
            pipe = s.GetGraphicsPipelineObject()
            row = {"event": a.eventId, "indices": a.numIndices}
            for stg in (rd.ShaderStage.Vertex, rd.ShaderStage.Pixel):
                refl = s.GetShaderReflection(stg)
                if refl is None:
                    continue
                for ci, cb in enumerate(refl.constantBlocks):
                    if cb.name != want or want in row:
                        continue
                    bd = s.GetConstantBlock(stg, ci, 0).descriptor
                    vs = ctl.GetCBufferVariableContents(pipe, s.GetShader(stg), stg, refl.entryPoint, ci, bd.resource, bd.byteOffset, bd.byteSize)
                    row[want] = {v.name: var_json(v) for v in vs}
            f.write(json.dumps(row) + "\n")
    ctl.Shutdown()
    cap.Shutdown()


main()
