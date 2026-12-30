#!/usr/bin/env python3
"""Generate THIRD-PARTY-NOTICES.txt for the Windows desktop app.

    python3 scripts/gen-third-party-notices.py          # rewrite the file
    python3 scripts/gen-third-party-notices.py --check  # fail if it is out of date

Run it after any change to Cargo.lock or the desktop fonts, and before a release.
Needs cargo. It reads the Rust libraries that fraglink.exe is built with and copies
their licence and NOTICE files from the downloaded crate sources.

It stops with an error when something needs a person: a library from outside
crates.io, a licence with no full text here, or a library without any licence
file that has no entry in NO_FILE_HOLDERS.

It only covers Rust libraries automatically. Fonts, artwork, installer parts and
anything copied into apps/desktop/ui are listed by hand below.
"""
from __future__ import annotations

import json
import os
import pathlib
import re
import struct
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "THIRD-PARTY-NOTICES.txt"
TARGET = "x86_64-pc-windows-msvc"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
RULE = "=" * 78

# Libraries whose published package has no licence file. Check the upstream
# project before adding or changing an entry.
UNIC = "Copyright 2017 The UNIC Project Developers (from the source file headers)."
WEBVIEW2_HOLDER = "Copyright (c) 2021 Bill Avery"
WEBVIEW2 = (f"{WEBVIEW2_HOLDER} (from the upstream project licence, "
            "https://github.com/wravery/webview2-rs/blob/master/LICENSE; the package has no "
            "licence file).")
# Upstream copyright lines to print with the MIT permission notice, for packages
# whose own project licence is MIT but which do not ship it.
UPSTREAM_MIT = {name: WEBVIEW2_HOLDER for name in
                ("webview2-com", "webview2-com-macros", "webview2-com-sys")}
NO_FILE_HOLDERS = {
    "alloc-stdlib": "Copyright (c) 2016 Dropbox, Inc. (licence of the same source repository, "
                    "see alloc-no-stdlib).",
    "selectors": "The Servo Project Developers (package authors).",
    "unic-char-property": UNIC,
    "unic-char-range": UNIC,
    "unic-common": UNIC,
    "unic-ucd-ident": UNIC,
    "unic-ucd-version": UNIC,
    "webview2-com": WEBVIEW2,
    "webview2-com-macros": WEBVIEW2,
    "webview2-com-sys": WEBVIEW2,
}

# Full standard texts, taken from packages pinned by Cargo.lock.
# id: (library, file, drop the library's own copyright lines)
STANDARD = {
    "MIT": ("serde", "LICENSE-MIT", True),
    "Apache-2.0": ("serde", "LICENSE-APACHE", False),
    "MPL-2.0": ("cssparser", "LICENSE", False),
    "BSD-3-Clause": ("alloc-no-stdlib", "LICENSE", True),
    "BSD-2-Clause": ("zerocopy", "LICENSE-BSD", True),
    "ISC": ("untrusted", "LICENSE.txt", True),
    "Zlib": ("foldhash", "LICENSE", True),
    "Unicode-3.0": ("unicode-ident", "LICENSE-UNICODE", False),
    "CDLA-Permissive-2.0": ("webpki-roots", "LICENSE", False),
}

NOTICE_FILE = re.compile(r"(?i)^(licen[cs]e|copying|copyright|notice|unlicense)")
# Folders inside a package that are not compiled into the app. SQLCipher is an
# optional libsqlite3-sys feature that Fraglink does not turn on.
SKIP_DIRS = {"tests", "benches", "examples", "sqlcipher", "target"}


def cargo(*args: str) -> str:
    return subprocess.run(["cargo", *args], cwd=ROOT, check=True,
                          stdout=subprocess.PIPE, encoding="utf-8").stdout


def read(path: pathlib.Path) -> str:
    data = path.read_bytes()
    try:
        text = data.decode("utf-8-sig")
    except UnicodeDecodeError:
        text = data.decode("latin-1")
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    return "\n".join(line.rstrip() for line in text.split("\n")).strip("\n")


def libraries() -> list[dict]:
    meta = json.loads(cargo("metadata", "--locked", "--format-version", "1",
                            "--filter-platform", TARGET))
    tree = cargo("tree", "--locked", "-p", "fraglink-desktop", "--target", TARGET,
                 "-e", "normal", "--prefix", "none", "-f", "{p}")
    wanted = {(w[0], w[1].lstrip("v")) for w in (line.split() for line in tree.splitlines()) if w}
    packages = {(p["name"], p["version"]): p for p in meta["packages"]}
    out = []
    for key in sorted(wanted):
        package = packages[key]
        if package["source"] is None:  # Fraglink's own crates
            continue
        if package["source"] != CRATES_IO:
            sys.exit(f"{key[0]} {key[1]} is not from crates.io; review its notices by hand")
        out.append(package)
    return out


def licence_files(package: dict) -> list[tuple[str, str]]:
    base = pathlib.Path(package["manifest_path"]).parent
    found = {}
    for path in base.rglob("*"):
        rel = path.relative_to(base)
        if (path.is_file() and NOTICE_FILE.match(path.name) and path.suffix not in (".rs", ".py")
                and not SKIP_DIRS.intersection(rel.parts[:-1])):
            found[rel.as_posix()] = path
    if package.get("license_file"):
        path = base / package["license_file"]
        found.setdefault(path.name, path)
    return [(name, read(found[name])) for name in sorted(found)]


def satisfiable(expression: str) -> bool:
    """True when the standard texts here are enough to comply with the expression."""
    tokens = re.findall(r"\(|\)|[^\s()]+", expression.replace("/", " OR "))

    def either() -> bool:
        value = both()
        while tokens and tokens[0] == "OR":
            tokens.pop(0)
            value = both() or value
        return value

    def both() -> bool:
        value = one()
        while tokens and tokens[0] == "AND":
            tokens.pop(0)
            value = one() and value
        return value

    def one() -> bool:
        token = tokens.pop(0)
        if token == "(":
            value = either()
            tokens.pop(0)
            return value
        if tokens and tokens[0] == "WITH":
            del tokens[:2]
            return False
        return token in STANDARD

    return either()


def standard_text(crates: list[dict], licence: str) -> str:
    name, file, strip = STANDARD[licence]
    for package in crates:
        path = pathlib.Path(package["manifest_path"]).parent / file
        if package["name"] == name and path.is_file():
            text = read(path)
            if strip:
                lines = [re.sub(r"^// ?", "", line) for line in text.split("\n")]
                text = "\n".join(line for line in lines if not re.match(
                    r"\s*(Copyright\b.*\d{4}|All rights reserved)", line)).strip("\n")
            return text
    sys.exit(f"cannot find {name}/{file} for the {licence} text; update STANDARD")


def vera_notice() -> str:
    """The Bitstream Vera notice, read from the name table of a font in this repo."""
    data = (ROOT / "apps/server/assets/DejaVuSans.ttf").read_bytes()
    for i in range(struct.unpack(">H", data[4:6])[0]):
        tag, _, offset, _ = struct.unpack(">4sIII", data[12 + i * 16:28 + i * 16])
        if tag != b"name":
            continue
        _, count, strings = struct.unpack(">HHH", data[offset:offset + 6])
        for j in range(count):
            platform, _, _, name_id, length, start = struct.unpack(
                ">6H", data[offset + 6 + j * 12:offset + 18 + j * 12])
            if name_id != 13:
                continue
            raw = data[offset + strings + start:offset + strings + start + length]
            text = raw.decode("utf-16-be" if platform in (0, 3) else "latin-1")
            head, tail = "Bitstream Vera Fonts Copyright", "Arev Fonts Copyright"
            if head in text and tail in text:
                section = text[text.index(head):text.index(tail)]
                return "\n".join(line.rstrip() for line in section.split("\n")).strip()
    sys.exit("Bitstream Vera notice not found in DejaVuSans.ttf")


def section(title: str, body: str) -> str:
    return f"{RULE}\n{title}\n{RULE}\n\n{body}\n"


def build() -> str:
    crates = libraries()
    fonts = ROOT / "apps/desktop/ui/fonts"
    listed, mpl, texts, problems = [], [], {}, []
    for package in crates:
        name, version = package["name"], package["version"]
        label = f"{name} {version}"
        expression = package["license"] or "see its licence file"
        files = licence_files(package)
        source = f"https://crates.io/crates/{name}/{version}"
        entry = f"{label}\n    Licence: {expression}\n    Package: {source}"
        if package["repository"]:
            entry += f"\n    Project: {package['repository']}"
        if package["authors"]:
            entry += f"\n    Authors: {', '.join(package['authors'])}"
        if not files:
            if name not in NO_FILE_HOLDERS:
                problems.append(f"{label}: no licence file, add it to NO_FILE_HOLDERS")
            elif not satisfiable(expression):
                problems.append(f"{label}: no full text for {expression}")
            else:
                entry += f"\n    Note: {NO_FILE_HOLDERS[name]}"
                if name in UPSTREAM_MIT:
                    files = [("upstream LICENSE",
                              f"MIT License\n\n{UPSTREAM_MIT[name]}\n\n{standard_text(crates, 'MIT')}")]
        for file, text in files:
            # Group copies that differ only in line wrapping; the first one is printed.
            texts.setdefault(" ".join(text.split()), (text, []))[1].append(f"{label} ({file})")
        listed.append(entry)
        if "MPL-2.0" in expression:
            mpl.append(f"{label}\n    https://crates.io/api/v1/crates/{name}/{version}/download")
    if problems:
        sys.exit("\n".join(problems))

    parts = [
        "Fraglink third-party notices\n"
        "============================\n\n"
        "Fraglink itself is proprietary software. Copyright (c) 2026 Lucrona.\n"
        "All rights reserved. See LICENSE.txt (LICENSE in the source repository).\n\n"
        "The Windows app includes the third-party components below. Each one stays\n"
        "under its own licence, and Fraglink's terms do not change those licences.\n\n"
        "Generated by scripts/gen-third-party-notices.py. Do not edit by hand.\n",

        section("Fonts", f"""\
Russo One, by Jovanny Lemonad
    File: fonts/RussoOne-Regular.ttf (inside fraglink.exe)
    Licence: SIL Open Font License 1.1, full text below.
    Also used for the lettering of the older chain-link Fraglink wordmark,
    which the app still shows in places.

Wine project Tahoma replacement fonts
    Files: fonts/tahoma.ttf and fonts/tahomabd.ttf (inside fraglink.exe)
    Copyright (c) 2004 Larry Snyder, based on Bitstream Vera Sans,
    Copyright (c) 2003 by Bitstream, Inc.
    Licence: GNU Lesser General Public License, version 2.1 or later,
    full text below. The Bitstream Vera notice follows it.
    The fonts are included unchanged. Their source is in the Wine project,
    https://gitlab.winehq.org/wine/wine (fonts/tahoma.sfd and
    fonts/tahomabd.sfd). tahoma.ttf matches Wine commit e2cbfb68 and
    tahomabd.ttf matches Wine commit a04343a4."""),

        section("Russo One: SIL Open Font License 1.1", read(fonts / "RussoOne-OFL.txt")),
        section("Wine fonts: GNU Lesser General Public License 2.1", read(fonts / "LICENSE-wine-tahoma.txt")),
        section("Wine fonts: Bitstream Vera notice", vera_notice()),

        section("Logo lettering", """\
The current Split Orbit logo uses lettering from Saira Expanded Bold, converted
to outlines, so no Saira font file is included. Saira is Copyright 2016 The
Saira Project Authors (https://github.com/Omnibus-Type/Saira), SIL Open Font
License 1.1.

The older chain-link wordmark uses Russo One lettering, converted to outlines
(see Fonts above)."""),

        section("Service logos", """\
The Steam, Discord and Battle.net icons on the Connections screen
(brand-steam.svg, brand-discord.svg and brand-battlenet.svg) come from Simple
Icons (https://github.com/simple-icons/simple-icons), released under CC0 1.0.

Steam, Discord and Battle.net names and logos are trademarks of Valve
Corporation, Discord Inc. and Blizzard Entertainment, Inc. They are shown only
to identify those services."""),

        section("Installers", """\
The setup program is built with NSIS (Nullsoft Scriptable Install System),
under the zlib/libpng licence, with compression modules under the zlib/libpng,
bzip2 and Common Public License 1.0 licences: https://nsis.sourceforge.io/License
It includes the Tauri NSIS helper plugin (Tauri project, MIT OR Apache-2.0):
https://github.com/tauri-apps/nsis-tauri-utils

The MSI package is built with the WiX Toolset, under the Microsoft Reciprocal
License: https://wixtoolset.org"""),

        section("Microsoft WebView2 loader", """\
fraglink.exe includes the static WebView2 loader from the Microsoft WebView2
SDK, as packaged in the webview2-com-sys library.

Microsoft's licence follows, as published in LICENSE.txt of the NuGet package
Microsoft.Web.WebView2 1.0.4314.35:
https://www.nuget.org/packages/Microsoft.Web.WebView2

Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE."""),

        section("Rust standard library and SQLite", """\
fraglink.exe includes the Rust standard library, Copyright (c) The Rust Project
Developers, MIT OR Apache-2.0 (standard texts below). Notices for the code it
contains are at https://github.com/rust-lang/rust/blob/master/COPYRIGHT

fraglink.exe includes SQLite, which its authors have placed in the public
domain: https://sqlite.org/copyright.html"""),

        section("Rust libraries", "fraglink.exe is built with these libraries, including Tauri.\n"
                "Their licence and NOTICE files are reproduced further down.\n\n" + "\n".join(listed)),

        section("Source code for libraries under the Mozilla Public License 2.0",
                "These libraries are included unchanged. Their source code, under the\n"
                "MPL-2.0, can be downloaded here:\n\n" + "\n".join(mpl)),
    ]
    parts.append(section("Licence and NOTICE files from the libraries",
                         "Identical files are printed once, with every library they apply to."))
    for text, users in sorted(texts.values(), key=lambda item: item[1][0]):
        parts.append("-" * 78 + "\nApplies to: " + ",\n    ".join(users) + "\n" + "-" * 78
                     + "\n\n" + text + "\n")
    parts.append(section("Standard licence texts",
                         "For libraries and components above that do not carry their own copy.\n"
                         "Copyright holders are named with each component."))
    for licence in STANDARD:
        parts.append(f"--- {licence} " + "-" * (72 - len(licence)) + "\n\n"
                     + standard_text(crates, licence) + "\n")
    return "\n".join(parts)


def main() -> None:
    if sys.argv[1:] not in ([], ["--check"]):
        sys.exit(__doc__)
    text = build()
    if sys.argv[1:]:
        if not OUTPUT.is_file() or OUTPUT.read_text(encoding="utf-8") != text:
            sys.exit("THIRD-PARTY-NOTICES.txt is out of date: run "
                     "python3 scripts/gen-third-party-notices.py")
        print("THIRD-PARTY-NOTICES.txt is up to date")
        return
    temp = OUTPUT.with_suffix(f".tmp{os.getpid()}")
    temp.write_text(text, encoding="utf-8", newline="\n")
    os.replace(temp, OUTPUT)
    print(f"wrote {OUTPUT.name}: {len(text.encode('utf-8'))} bytes")


if __name__ == "__main__":
    main()
