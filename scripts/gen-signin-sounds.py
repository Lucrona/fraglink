#!/usr/bin/env python3
"""Generate Fraglink sign-in/out sounds from scratch: sine tones only, no samples. Written 31 Dec 2026."""
import math, struct, sys, wave
SR = 22050
C5, D6, E5, F4, G5, A4 = 523.25, 1174.66, 659.25, 349.23, 783.99, 440.0
# name: (peak, [(freq, seconds, attack, release)], gap)
S = {
 "default-signin": (.26, [(G5,.11,.012,.030),(D6,.16,.012,.060)], .020),
 "default-signout": (.22, [(G5,.12,.012,.040),(C5,.18,.012,.080)], .020),
 "soft-signin": (.14, [(A4,.14,.040,.050),(E5,.20,.050,.090)], .020),
 "soft-signout": (.12, [(C5,.14,.040,.060),(F4,.22,.050,.110)], .020),
}
for name,(peak,notes,gap) in S.items():
    out=[]
    for f,sec,a,r in notes:
        n=int(SR*sec)
        out += [peak*min(1,i/(a*SR),(n-i)/(r*SR))*math.sin(2*math.pi*f*i/SR) for i in range(n)]
        out += [0]*int(SR*gap)
    with wave.open(f"{sys.argv[1]}/{name}.wav","wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR)
        w.writeframes(b"".join(struct.pack("<h",int(max(-1,min(1,s))*32767)) for s in out))
