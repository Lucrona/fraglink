#!/usr/bin/env python3
"""Synthesise the friend-request sounds (apps/desktop/src-tauri/sounds/*-request.wav).

Made from plain sine tones here, so there's no third-party audio or licence to
worry about. Same format and style as the sign-in/out sounds: 22050 Hz mono
16-bit, short linear fades. Fraglink pack: three quick rising notes (G5 B5 D6).
Soft pack: the same shape, lower and quieter (C5 E5 G5).

    python3 scripts/gen-request-sounds.py
"""
import math
import struct
import wave
from pathlib import Path

SR = 22050
OUT = Path(__file__).resolve().parent.parent / "apps/desktop/src-tauri/sounds"


def tone(freq, secs, peak, attack, release):
    n = int(SR * secs)
    a, r = int(SR * attack), int(SR * release)
    out = []
    for i in range(n):
        env = min(1.0, i / a if a else 1.0, (n - i) / r if r else 1.0)
        out.append(peak * env * math.sin(2 * math.pi * freq * i / SR))
    return out


def silence(secs):
    return [0.0] * int(SR * secs)


def write(name, samples):
    with wave.open(str(OUT / name), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes(b"".join(struct.pack("<h", int(max(-1, min(1, s)) * 32767)) for s in samples))


def chime(notes, peak, note_s, gap_s, last_s, attack, release):
    s = []
    for i, f in enumerate(notes):
        last = i == len(notes) - 1
        s += tone(f, last_s if last else note_s, peak, attack, release * (2 if last else 1))
        s += silence(0.02 if last else gap_s)
    return s


if __name__ == "__main__":
    write("default-request.wav", chime([783.99, 987.77, 1174.66], 0.24, 0.075, 0.015, 0.17, 0.012, 0.025))
    write("soft-request.wav", chime([523.25, 659.25, 783.99], 0.13, 0.09, 0.015, 0.2, 0.035, 0.04))
