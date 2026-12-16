#!/usr/bin/env python3
"""Captioned App Store frames around real app screenshots, rendered by headless Chrome.

    python3 frame.py slides.json

slides.json:
    {"device": "iphone" | "ipad" | "duo" | "header" | "android" | "feature",
     "out_dir": "docs/app-store",
     "slides": [{"name": "01-gave", "title": "Gi penger som en ekte gave",
                 "sub": "Pakket inn, med navn og hilsen", "screen": "/abs/path/inner.png",
                 "closed": "/abs/path/outer.png"}]}

`screen` is a simulator screenshot at the device's native size. For "duo", a slide with
`closed` shows the closed phone (outer screen) beside the unfolded one (`screen`) with a
"Brett ut" arrow. For "header" and "feature", give `screens` (three paths) instead of `screen`.
Output: <out_dir>/<prefix><name>.png at the exact pixel size App Store Connect wants.
"""
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
FONT = os.path.abspath(os.path.join(HERE, "../../../../static/fonts/Fraunces72ptSoft-SemiBold.otf"))

# Canvas in CSS px; times dpr gives App Store Connect's pixel size.
DEVICES = {
    # 6.9" 1320x2868 (resize to 1206x2622 for the required 6.3" slot, see SKILL.md)
    "iphone": dict(w=440, h=956, dpr=3, prefix="", h1=35, sub=17, pad="62px 34px 0",
                   shot=(1320, 2868), frame=dict(top=212, width=318, border=9, radius=52)),
    # 13" 2064x2752
    "ipad": dict(w=1032, h=1376, dpr=2, prefix="ipad-", h1=58, sub=27, pad="70px 60px 0",
                 shot=(2064, 2752), frame=dict(top=250, width=792, border=16, radius=40)),
    # iPhone Duo, unfolded inner screen: landscape 2853x2007
    "duo": dict(w=951, h=669, dpr=3, prefix="duo-", h1=36, sub=18, pad="30px 40px 0",
                shot=(2853, 2007), frame=dict(top=128, width=690, border=7, radius=30)),
    # Product page header 3840x1646
    "header": dict(w=1920, h=823, dpr=2, prefix="", h1=76, sub=28, pad="0",
                   shot=(1320, 2868), frame=None),
    # Google Play phone screenshot 1080x1920 (9:16) around an emulator capture (Pixel 8, 1080x2400)
    "android": dict(w=360, h=640, dpr=3, prefix="", h1=27, sub=14, pad="38px 24px 0",
                    shot=(1080, 2400), frame=dict(top=134, width=208, border=6, radius=25)),
    # Google Play feature graphic 1024x500: text left, three Android screens right
    "feature": dict(w=512, h=250, dpr=2, prefix="", h1=25, sub=11, pad="0",
                    shot=(1080, 2400), frame=None),
}

BASE_CSS = """
@font-face{{font-family:F;src:url(file://{font})}}
html,body{{margin:0;width:{w}px;height:{h}px;overflow:hidden}}
body{{background:radial-gradient(90% 110% at 50% 0%,#1f6a52 0%,#124a3a 50%,#0b3328 100%);
 font-family:-apple-system,"SF Pro Text","Helvetica Neue",sans-serif;color:#fbf3e4;position:relative}}
h1{{font-family:F,Georgia,serif;font-weight:600;font-size:{h1}px;line-height:1.08;margin:0;padding:{pad};
 text-align:center;text-wrap:balance}}
p{{margin:10px 0 0;text-align:center;font-size:{sub}px;font-weight:600;color:#e9c86a;text-wrap:balance}}
.tlf{{position:absolute;background:#0a0a0a;box-shadow:0 0 0 1.5px #3a3a3a,0 24px 50px rgba(0,0,0,.45)}}
.tlf img{{display:block;width:100%;height:100%;object-fit:cover}}
.brett::after{{content:"";position:absolute;top:0;bottom:0;left:50%;width:14px;margin-left:-7px;
 background:linear-gradient(90deg,rgba(0,0,0,0),rgba(0,0,0,.06) 40%,rgba(255,255,255,.05) 55%,rgba(0,0,0,0))}}
.lukket{{border:7px solid #0a0a0a;border-left-width:11px;border-radius:12px 34px 34px 12px}}
.lukket img{{border-radius:4px 27px 27px 4px}}
.lukket::before{{content:"";position:absolute;left:-11px;top:-7px;bottom:-7px;width:6px;
 border-radius:12px 0 0 12px;background:linear-gradient(90deg,#2b2b2b,#111)}}
.pil{{position:absolute;font-family:F,Georgia,serif;color:#e9c86a;text-align:center;font-size:17px}}
.pil svg{{display:block;margin:0 auto 6px}}
"""

ARROW = ('<svg width="84" height="40" viewBox="0 0 84 40"><path d="M4 30 C 28 4, 56 4, 76 22" fill="none" '
         'stroke="#e9c86a" stroke-width="3.5" stroke-linecap="round"/><path d="M64 22 L78 24 L74 10" fill="none" '
         'stroke="#e9c86a" stroke-width="3.5" stroke-linecap="round" stroke-linejoin="round"/></svg>Brett ut')


def phone(src, left, top, width, sw, sh, border, radius, cls="", extra=""):
    height = width * sh / sw
    return (f'<div class="tlf {cls}" style="{extra}left:{left:.1f}px;top:{top:.1f}px;width:{width:.1f}px;'
            f'height:{height:.1f}px;border:{border}px solid #0a0a0a;border-radius:{radius}px">'
            f'<img src="file://{src}" style="border-radius:{radius - border}px"></div>')


def body(dev, d, s):
    if dev == "header":
        a, b, c = s["screens"]
        sw, sh = d["shot"]
        return (f'<div style="position:absolute;left:270px;top:50%;transform:translateY(-50%);width:590px">'
                f'<h1 style="text-align:left">{s["title"]}</h1><p style="text-align:left">{s["sub"]}</p></div>'
                + phone(a, 890, 150, 262, sw, sh, 8, 44, extra="transform:rotate(-6deg);")
                + phone(b, 1140, 110, 262, sw, sh, 8, 44, extra="z-index:2;")
                + phone(c, 1390, 150, 262, sw, sh, 8, 44, extra="transform:rotate(6deg);"))
    if dev == "feature":
        a, b, c = s["screens"]
        sw, sh = d["shot"]
        return (f'<div style="position:absolute;left:34px;top:50%;transform:translateY(-50%);width:200px">'
                f'<h1 style="text-align:left">{s["title"]}</h1><p style="text-align:left;margin-top:6px">{s["sub"]}</p></div>'
                + phone(a, 236, 34, 84, sw, sh, 3, 12, extra="transform:rotate(-6deg);")
                + phone(b, 316, 22, 84, sw, sh, 3, 12, extra="z-index:2;")
                + phone(c, 396, 34, 84, sw, sh, 3, 12, extra="transform:rotate(6deg);"))
    head = f'<h1>{s["title"]}</h1><p>{s["sub"]}</p>'
    f = d["frame"]
    sw, sh = d["shot"]
    if dev == "duo" and s.get("closed"):
        ch, ow, top = 380, 470, 165
        cw = ch * 466 / 678
        oh = ow * sh / sw
        return (head + f'<div class="tlf lukket" style="left:36px;top:{top}px;width:{cw:.1f}px;height:{ch}px">'
                f'<img src="file://{s["closed"]}"></div>'
                f'<div class="pil" style="left:{36 + cw + 24:.0f}px;top:{top + ch / 2 - 40:.0f}px;width:104px">{ARROW}</div>'
                + phone(s["screen"], d["w"] - 36 - ow - 14, top + (ch - oh) / 2, ow, sw, sh, 7, 30, "brett"))
    left = (d["w"] - f["width"]) / 2 - f["border"]
    return head + phone(s["screen"], left, f["top"], f["width"], sw, sh, f["border"], f["radius"],
                        "brett" if dev == "duo" else "")


def main():
    cfg = json.load(open(sys.argv[1]))
    dev = cfg["device"]
    d = DEVICES[dev]
    out_dir = os.path.abspath(cfg["out_dir"])
    os.makedirs(out_dir, exist_ok=True)
    tmp = tempfile.mkdtemp(prefix="frame-")
    css = BASE_CSS.format(font=FONT, **{k: d[k] for k in ("w", "h", "h1", "sub", "pad")})
    plan = []
    for s in cfg["slides"]:
        path = os.path.join(tmp, s["name"] + ".html")
        with open(path, "w") as fh:
            fh.write('<!DOCTYPE html><html><head><meta charset="utf-8">'
                     '<meta name="viewport" content="width=device-width,initial-scale=1">'
                     f"<style>{css}</style></head><body>{body(dev, d, s)}</body></html>")
        out = os.path.join(out_dir, d["prefix"] + s["name"] + ".png")
        plan.append({"vp": {"w": d["w"], "h": d["h"], "dpr": d["dpr"], "top": 0, "bottom": 0, "dev": "Macintosh"},
                     "steps": [{"goto": "file://" + path}, {"wait": 600}, {"shot": out}]})
    plan_path = os.path.join(tmp, "plan.json")
    json.dump(plan, open(plan_path, "w"))
    subprocess.run(["node", os.path.join(HERE, "cap.mjs"), plan_path], check=True)
    for p in plan:
        out = p["steps"][-1]["shot"]
        size = subprocess.run(["sips", "-g", "pixelWidth", "-g", "pixelHeight", out],
                              capture_output=True, text=True).stdout.split()
        want = (str(d["w"] * d["dpr"]), str(d["h"] * d["dpr"]))
        got = (size[-3], size[-1])
        assert got == want, f"{out}: {got} != {want}"
    print(f"{len(plan)} frames in {out_dir}")


if __name__ == "__main__":
    main()
