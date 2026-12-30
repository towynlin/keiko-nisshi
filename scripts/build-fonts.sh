#!/usr/bin/env bash
# Fetch the web fonts into crates/keiko-web/public/fonts and write crates/keiko-web/fonts.css.
# Rerun after adding a term to seed/glossary.toml: Kaisei Tokumin is cut down to its characters.
# Needs python3 (3.11 or later) and network. Files are named by hash, so they cache forever.
set -euo pipefail
cd "$(dirname "$0")/.."
python3 - <<'PY'
import hashlib, pathlib, re, tomllib, urllib.parse, urllib.request

web = pathlib.Path("crates/keiko-web")
out = web / "public/fonts"
out.mkdir(parents=True, exist_ok=True)
# Google serves woff2 only to browsers it knows.
UA = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36"


def get(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": UA})) as r:
        return r.read()


terms = tomllib.loads(pathlib.Path("seed/glossary.toml").read_text())["term"]
kana = "".join(map(chr, [*range(0x3041, 0x3097), *range(0x30A1, 0x30FD)]))
jp = "".join(sorted(set("稽古日誌" + kana + "".join(t["kanji"] + t["kana"] for t in terms))))

FONTS = [
    # (query, file stem, subsets to keep, license directory)
    ("family=IBM+Plex+Sans:wght@400..700", "ibm-plex-sans", ("latin-ext", "latin"), "ibmplexsans"),
    ("family=Source+Serif+4:wght@500..700", "source-serif-4", ("latin-ext", "latin"), "sourceserif4"),
    ("family=Kaisei+Tokumin:wght@500&text=" + urllib.parse.quote(jp), "kaisei-tokumin", None, "kaiseitokumin"),
]

for old in out.iterdir():
    old.unlink()
css = "/* Written by scripts/build-fonts.sh. Don't edit. */\n"
for query, stem, keep, license_dir in FONTS:
    sheet = get(f"https://fonts.googleapis.com/css2?{query}&display=swap").decode()
    for subset, face in re.findall(r"(?:/\* ([\w-]+) \*/\s*)?(@font-face \{.*?\})", sheet, re.S):
        if keep and subset not in keep:
            continue
        url = re.search(r"url\((.*?)\)", face)[1]
        body = get(url)
        name = "-".join(filter(None, [stem, subset, hashlib.sha256(body).hexdigest()[:16]])) + ".woff2"
        (out / name).write_bytes(body)
        css += face.replace(url, f"/app/fonts/{name}") + "\n"
        print(f"{len(body):>7} {name}")
    text = get(f"https://raw.githubusercontent.com/google/fonts/main/ofl/{license_dir}/OFL.txt")
    (out / f"{stem}-OFL.txt").write_bytes(text)
(web / "fonts.css").write_text(css)
PY
