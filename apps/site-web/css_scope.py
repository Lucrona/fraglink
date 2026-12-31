"""Lets the live layout and the retro desktop layout share a page without their CSS mixing.

Phones load the live site.css and option-d.css untouched. Wider screens load:
  desk.css        the live CSS, with every rule kept out of `.retro` containers
  retro-desk.css  retro.css, with every rule kept inside them
"""
import re

# Zero specificity, so both cascades are unchanged. A `.live-in` block inside `.retro` opts back
# into the live CSS.
OUTSIDE = ":where(:not(.retro *),.live-in,.live-in *)"
INSIDE = ":where(:not(.live-in,.live-in *))"


def _split(text, sep):
    """Split on `sep` outside brackets and quotes."""
    out, depth, quote, cur = [], 0, "", ""
    for ch in text:
        if quote:
            quote = "" if ch == quote else quote
        elif ch in "\"'":
            quote = ch
        elif ch in "([":
            depth += 1
        elif ch in ")]":
            depth -= 1
        elif ch == sep and not depth:
            out.append(cur)
            cur = ""
            continue
        cur += ch
    out.append(cur)
    return out


def _blocks(css):
    """Yield (prelude, body) for each top-level rule; body is None for `@x ...;`."""
    i, start, depth, quote, brace = 0, 0, 0, "", 0
    while i < len(css):
        ch = css[i]
        if quote:
            if ch == "\\":
                i += 1
            elif ch == quote:
                quote = ""
        elif ch in "\"'":
            quote = ch
        elif ch == "{":
            if not depth:
                brace = i
            depth += 1
        elif ch == "}":
            depth -= 1
            if not depth:
                yield css[start:brace].strip(), css[brace + 1:i]
                start = i + 1
        elif ch == ";" and not depth:
            yield css[start:i].strip(), None
            start = i + 1
        i += 1


def _walk(css, rule):
    out = []
    for prelude, body in _blocks(re.sub(r"/\*.*?\*/", "", css, flags=re.S)):
        if body is None:
            out.append(prelude + ";")
        elif prelude.startswith(("@media", "@supports")):
            out.append(f"{prelude}{{{_walk(body, rule)}}}")
        elif prelude.startswith("@"):  # @font-face, @keyframes
            out.append(f"{prelude}{{{body}}}")
        else:
            out.append(rule([s.strip() for s in _split(prelude, ",")], body))
    return "\n".join(out)


def _append(sel, where):
    # a pseudo-element must stay last
    m = re.search(r"::|:(?=(?:before|after|first-line|first-letter)\b)", sel)
    at = m.start() if m else len(sel)
    return (sel[:at] or "*") + ("*" if sel[:at].endswith((" ", ">", "+", "~")) else "") + where + sel[at:]


def _outside(sel):
    # `.pv3` is also the retro profile's own wrapper, so the old live `.pv3` rules must not
    # follow it into a `.live-in` block.
    return _append(sel, ":where(:not(.retro *))" if re.search(r"\.pv3(?![\w-])", sel) else OUTSIDE)


def exclude(css):
    """The live rules, matching nothing inside `.retro` (except in `.live-in`)."""
    return _walk(css, lambda sels, body: ",".join(map(_outside, sels)) + "{" + body + "}")


def _inside(sel):
    if sel == "*":
        return ".retro,.retro *"
    if sel in ("html", "body", ":root", "main"):
        return ".retro"
    m = re.match(r"((?:html|body)(?:[.#:\[][^\s>+~]*)?)\s+(.*)", sel)  # body.ff-x .y -> body.ff-x .retro .y
    if m:
        return f"{m.group(1)} .retro {m.group(2)}"
    return ".retro " + sel


def scope(css):
    """The retro rules, matching only inside `.retro`."""
    # the live CSS sets the root font size, which must not rescale the retro layout
    css = re.sub(r"(?<![\w.])(\d*\.?\d+)rem\b", lambda m: f"{float(m.group(1)) * 16:g}px", css)
    def rule(sels, body):
        if set(sels) <= {"html", "body"}:  # the page box itself belongs to the live CSS
            keep = [d for d in _split(body, ";") if d.split(":")[0].strip() in ("color", "font", "line-height", "font-family", "font-size")]
            return ".retro{" + ";".join(keep) + "}" if keep else ""
        if sels == ["main"]:
            return ""
        return ",".join(_append(s, INSIDE) for sel in sels for s in _split(_inside(sel), ",")) + "{" + body + "}"
    return _walk(css, rule)
