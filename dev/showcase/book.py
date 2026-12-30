#!/usr/bin/env python3
"""One passage of a public-domain text from Project Gutenberg, as a small EPUB that opens at it.

book.py <text file> <out.epub> <title> <author> <heading> <first words of the passage>"""
import html, re, sys, zipfile
src, out, title, author, heading, start = sys.argv[1:7]
STYLE = """h1{font-weight:500;font-size:1.9em;line-height:1.15;margin:.2em 0 .15em;hyphens:none}
.by{margin:0 0 1.5em;opacity:.65;text-indent:0}p{margin:0;text-indent:1.4em}.first{text-indent:0}
.first::first-letter{font-size:3.1em;line-height:.8;float:left;padding:.06em .08em 0 0}"""
text = open(src, encoding="utf-8-sig").read().replace("\r", "")
text = re.sub(r"\[\d+\]", "", text)
paragraphs = [" ".join(p.split()) for p in re.split(r"\n\s*\n", text)]
paragraphs = [p.replace("--", "—") for p in paragraphs]
at = next((i for i, p in enumerate(paragraphs) if start in p), None)
if at is None:
    sys.exit(f"book.py: {src} has no passage {start!r}")
paragraphs = paragraphs[at : at + 12]
paragraphs[0] = paragraphs[0][paragraphs[0].index(start) :]
def words(p):
    return re.sub(r"_(.+?)_", r"<em>\1</em>", html.escape(p))
e = html.escape
body = "".join(f"<p{' class=\"first\"' if i == 0 else ''}>{words(p)}</p>" for i, p in enumerate(paragraphs))
head = '<?xml version="1.0" encoding="utf-8"?>'
files = {
    "META-INF/container.xml": f'{head}<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
    '<rootfiles><rootfile full-path="b.opf" media-type="application/oebps-package+xml"/></rootfiles></container>',
    "b.opf": f'{head}<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="i">'
    f'<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="i">{e(title)}</dc:identifier>'
    f"<dc:title>{e(title)}</dc:title><dc:creator>{e(author)}</dc:creator><dc:language>en</dc:language>"
    '<meta property="dcterms:modified">2026-01-01T00:00:00Z</meta></metadata><manifest>'
    '<item id="p" href="p.xhtml" media-type="application/xhtml+xml"/>'
    '<item id="n" href="n.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest>'
    '<spine><itemref idref="p"/></spine></package>',
    "n.xhtml": f'{head}<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title/></head>'
    f'<body><nav epub:type="toc"><ol><li><a href="p.xhtml">{e(heading)}</a></li></ol></nav></body></html>',
    "p.xhtml": f'{head}<html xmlns="http://www.w3.org/1999/xhtml"><head><title>{e(heading)}</title><style>{STYLE}</style></head>'
    f'<body><h1>{e(heading)}</h1><p class="by">{e(author)}</p>{body}</body></html>',
}
with zipfile.ZipFile(out, "w") as z:
    z.writestr("mimetype", "application/epub+zip")
    for name, data in files.items():
        z.writestr(name, data, zipfile.ZIP_DEFLATED)
