"""Render the AgentLeash demo terminal log as a video (mp4, 1280x720, 30fps).

Reads demo_run.log and renders it as a terminal session: title card, then
the log lines revealed progressively with a scrolling terminal view.
All text in English.
"""
import subprocess
import sys

from PIL import Image, ImageDraw, ImageFont

W, H = 1280, 720
FPS = 30
LOG_PATH = sys.argv[1] if len(sys.argv) > 1 else "/home/hatch/workspace/crypto/agentleash/demo_run.log"
OUT_PATH = sys.argv[2] if len(sys.argv) > 2 else "/home/hatch/workspace/crypto/agentleash/demo_video.mp4"

BG = (13, 17, 23)          # dark terminal
FG = (201, 209, 217)       # light gray text
GREEN = (63, 185, 80)      # success
CYAN = (88, 166, 255)      # header / accent
YELLOW = (210, 153, 34)    # warning
RED = (248, 81, 73)        # error
DIM = (139, 148, 158)      # dim text
PROMPT = (63, 185, 80)

FONT_PATH = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"
FONT_BIG = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"

font = ImageFont.truetype(FONT_PATH, 18)
font_small = ImageFont.truetype(FONT_PATH, 15)
font_title = ImageFont.truetype(FONT_BIG, 56)
font_sub = ImageFont.truetype(FONT_PATH, 24)

# Terminal area
MARGIN_X = 36
MARGIN_TOP = 30
LINE_H = 25
MAX_LINES = (H - MARGIN_TOP - 20) // LINE_H


def color_for(line: str):
    if line.startswith("="):
        return CYAN
    if line.startswith("Step "):
        return CYAN
    if "rejected as expected" in line or "ExceedsPerTx" in line or "PolicyRevoked" in line or "denied pay" in line:
        return YELLOW
    if "succeeded" in line or "Demo complete" in line or "OK" in line or "Verified:" in line or "issued" in line and "credits" in line or "Confirmed on testnet" in line:
        return GREEN
    if "ERROR" in line or "failed" in line.lower():
        return RED
    if line.strip().startswith(("Owner", "Agent", "Recipient", "Contract", "version", "derived", "SAC", "Creating")):
        return DIM
    return FG


def wrap_line(line: str, max_chars: int):
    """Wrap a long line to fit the terminal width."""
    if len(line) <= max_chars:
        return [line]
    out = []
    while len(line) > max_chars:
        out.append(line[:max_chars])
        line = "  " + line[max_chars:]
    out.append(line)
    return out


def render_frame(visible_lines, title_mode=False, title_text=None, sub_text=None):
    img = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(img)
    if title_mode:
        # Title card
        d.text((W // 2, H // 2 - 90), title_text, font=font_title, fill=CYAN, anchor="mm")
        d.text((W // 2, H // 2 - 10), sub_text, font=font_sub, fill=FG, anchor="mm")
        d.text((W // 2, H // 2 + 60), "Stellar Hacks: Full Orbit  •  Soroban  •  Testnet",
               font=font_small, fill=DIM, anchor="mm")
        return img
    y = MARGIN_TOP
    for line in visible_lines:
        d.text((MARGIN_X, y), line, font=font, fill=color_for(line))
        y += LINE_H
    return img


def frames():
    # --- Title card (3s) ---
    title_img = render_frame([], title_mode=True,
                             title_text="AgentLeash",
                             sub_text="A spending-limit vault for AI agents on Stellar")
    for _ in range(3 * FPS):
        yield title_img

    # --- Terminal log ---
    raw = open(LOG_PATH, encoding="utf-8").read().splitlines()
    # Build the full wrapped line list
    max_chars = 104  # 18px DejaVu Sans Mono ~11px/char; (1280-72)/11 = 109, keep margin
    lines = []
    for ln in raw:
        if ln.strip() == "":
            lines.append("")
        else:
            lines.extend(wrap_line(ln, max_chars))
    # Reveal progressively, scrolling
    total = len(lines)
    # Show first screenful, then add one line every few frames
    shown = 0
    # Start with a prompt line
    prompt = "$ python agent_demo.py"
    display = [prompt]
    yield from _hold(render_frame(display), 1 * FPS)
    for i, ln in enumerate(lines):
        display.append(ln)
        # Keep only the last MAX_LINES lines (scroll)
        if len(display) > MAX_LINES:
            display = display[-MAX_LINES:]
        # Hold each new line briefly (faster for long output)
        hold = 6 if ln.strip() else 2
        yield from _hold(render_frame(display), hold)
    # Hold the final screen (4s)
    yield from _hold(render_frame(display), 4 * FPS)
    # End card (3s)
    end_img = render_frame([], title_mode=True,
                           title_text="AgentLeash",
                           sub_text="Contract: CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2")
    for _ in range(3 * FPS):
        yield end_img


def _hold(img, n):
    for _ in range(n):
        yield img


def main():
    cmd = [
        "ffmpeg", "-y",
        "-f", "rawvideo",
        "-pix_fmt", "rgb24",
        "-s", f"{W}x{H}",
        "-r", str(FPS),
        "-i", "-",
        "-c:v", "libx264",
        "-pix_fmt", "yuv420p",
        "-r", str(FPS),
        "-movflags", "+faststart",
        OUT_PATH,
    ]
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    count = 0
    for frame in frames():
        proc.stdin.write(frame.tobytes())
        count += 1
    proc.stdin.close()
    proc.wait()
    print(f"frames: {count}, duration: {count / FPS:.1f}s, rc={proc.returncode}")
    print("wrote", OUT_PATH)


if __name__ == "__main__":
    main()
