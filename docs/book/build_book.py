#!/usr/bin/env python3
"""
2-Pass Technical Reference Compiler for:
  "S3-Hive Technical Reference (AI-Assisted Draft)"

Pipeline:
  1. Loads Front Matter + Part I..IV (14 Chapters) + Appendices A..D.
  2. Renders clean 7" x 9.1875" HTML5 technical reference with editorial
     typography, Rust syntax highlighting, inline SVG/JPG/PNG diagrams,
     quantitative charts, callouts, equations, and tables.
  3. Pass 1: Compiles to PDF via headless Google Chrome -> extracts exact page
     numbers for every Part, Chapter, Section, and Figure via PyMuPDF (fitz).
  4. Pass 2: Re-generates HTML with exact verified page numbers in Table of
     Contents & List of Figures -> renders via Chrome -> stamps alternating
     recto/verso running headers & Roman/Arabic page numbers + hierarchical
     clickable PDF Outline bookmarks via PyMuPDF.
"""

import html
import os
import re
import subprocess
import sys
from pathlib import Path

import fitz  # PyMuPDF

BOOK_DIR = Path(__file__).resolve().parent
ROOT_DIR = BOOK_DIR.parents[1]
sys.path.insert(0, str(BOOK_DIR))

from chapters.part1_foundations import get_chapters as get_part1
from chapters.part2_crypto_swarm import get_chapters as get_part2
from chapters.part3_biology_ai import get_chapters as get_part3
from chapters.part4_ecosystem_gpu import get_chapters as get_part4

CHROME_BIN = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
OUT_PDF = BOOK_DIR / "S3-Hive-Bio-Distributed-Object-Storage.pdf"
HTML_PATH = BOOK_DIR / "manuscript.html"


# =============================================================================
# INLINE MARKDOWN & LIGHTWEIGHT SYNTAX HIGHLIGHTER
# =============================================================================

RUST_KEYWORDS = {
    "pub", "fn", "struct", "enum", "impl", "trait", "let", "mut", "const", "static",
    "if", "else", "match", "for", "in", "while", "loop", "return", "break", "continue",
    "async", "await", "move", "use", "mod", "where", "type", "as", "ref", "self", "Self",
    "true", "false", "Some", "None", "Ok", "Err", "Result", "Option", "Vec", "String",
    "Arc", "RwLock", "DashMap", "Box", "Duration", "Instant", "PathBuf", "u8", "u16",
    "u32", "u64", "usize", "i32", "i64", "f32", "f64", "bool", "str",
}

BASH_KEYWORDS = {
    "export", "cargo", "docker", "curl", "aws", "restic", "rclone", "git", "python3",
    "jq", "echo", "mkdir", "cd", "sudo", "chmod",
}


def inline_md(text: str) -> str:
    """Convert inline `code`, **bold**, *italic*, and superscripts safely to HTML."""
    # Protect inline code first
    code_spans = []
    def _save_code(m):
        idx = len(code_spans)
        code_spans.append(f"<code>{html.escape(m.group(1))}</code>")
        return f"\x00CODE{idx}\x00"

    t = re.sub(r"`([^`]+)`", _save_code, text)
    t = html.escape(t)
    t = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", t)
    t = re.sub(r"\*([^*]+)\*", r"<em>\1</em>", t)
    for i, span in enumerate(code_spans):
        t = t.replace(f"\x00CODE{i}\x00", span)
    return t


def highlight_code(lang: str, src: str) -> str:
    """Clean, print-friendly syntax highlighter for Rust, Bash, HTTP, JSON, Text."""
    lines = src.splitlines()
    out_lines = []
    for line in lines:
        esc = html.escape(line)
        if lang == "rust":
            # Full-line or trailing comment
            comment = ""
            if "//" in esc:
                idx = esc.index("//")
                # avoid breaking http://
                if idx == 0 or esc[idx - 1] != ":":
                    comment = f'<span class="ck-com">{esc[idx:]}</span>'
                    esc = esc[:idx]
            # Strings
            esc = re.sub(r'(&quot;[^&]*?&quot;)', r'<span class="ck-str">\1</span>', esc)
            # Attributes #[...]
            esc = re.sub(r'(#\[[^\]]+\])', r'<span class="ck-attr">\1</span>', esc)
            # Numbers
            esc = re.sub(r'\b(0x[0-9a-fA-F_]+|\d+(?:\.\d+)?(?:_[a-z0-9]+)?)\b', r'<span class="ck-num">\1</span>', esc)
            # Keywords
            def _kw(m):
                w = m.group(1)
                if w in RUST_KEYWORDS:
                    return f'<span class="ck-kw">{w}</span>'
                if w[0].isupper() and len(w) > 1:
                    return f'<span class="ck-ty">{w}</span>'
                return w
            # Only highlight words outside existing span tags
            parts = re.split(r'(<span[^>]*>.*?</span>)', esc)
            for pi in range(0, len(parts), 2):
                parts[pi] = re.sub(r'\b([A-Za-z_][A-Za-z0-9_]*)\b', _kw, parts[pi])
            esc = "".join(parts) + comment
        elif lang in ("bash", "sh"):
            if esc.lstrip().startswith("#"):
                esc = f'<span class="ck-com">{esc}</span>'
            else:
                esc = re.sub(r'(&quot;[^&]*?&quot;)', r'<span class="ck-str">\1</span>', esc)
                for kw in BASH_KEYWORDS:
                    esc = re.sub(rf'(^|\s)({kw})\b', r'\1<span class="ck-kw">\2</span>', esc)
                esc = re.sub(r'(\s--?[a-zA-Z0-9_-]+)', r'<span class="ck-attr">\1</span>', esc)
        elif lang == "json":
            esc = re.sub(r'(&quot;[^&]+?&quot;)\s*:', r'<span class="ck-kw">\1</span>:', esc)
            esc = re.sub(r':\s*(&quot;[^&]*?&quot;)', r': <span class="ck-str">\1</span>', esc)
            esc = re.sub(r':\s*(\d+(?:\.\d+)?|true|false|null)\b', r': <span class="ck-num">\1</span>', esc)
        elif lang == "http":
            esc = re.sub(r'^(GET|PUT|POST|DELETE|HEAD|HTTP/1\.1)\b', r'<span class="ck-kw">\1</span>', esc)
            esc = re.sub(r'^([A-Za-z0-9-]+):', r'<span class="ck-attr">\1</span>:', esc)
        out_lines.append(esc)
    return "\n".join(out_lines)


def roman(n: int) -> str:
    vals = [(1000,"m"),(900,"cm"),(500,"d"),(400,"cd"),(100,"c"),(90,"xc"),
            (50,"l"),(40,"xl"),(10,"x"),(9,"ix"),(5,"v"),(4,"iv"),(1,"i")]
    res = []
    for v, sym in vals:
        while n >= v:
            res.append(sym)
            n -= v
    return "".join(res)


# =============================================================================
# TECHNICAL REFERENCE CSS (CLEAN 7" x 9.1875" PRINT LAYOUT)
# =============================================================================

BOOK_CSS = r"""
@page {
  size: 7in 9.1875in;
  margin: 0.68in 0.62in 0.66in 0.72in;
}
@page :first {
  size: 7in 9.1875in;
  margin: 0;
}

* { box-sizing: border-box; }
html, body {
  margin: 0; padding: 0;
  font-family: Georgia, "Iowan Old Style", "Palatino Linotype", "Book Antiqua", serif;
  font-size: 9.4pt;
  line-height: 1.48;
  color: #1c1c1e;
  background: #ffffff;
  -webkit-print-color-adjust: exact;
  print-color-adjust: exact;
}

/* Invisible white-on-white 1pt pagination anchor readable by PyMuPDF */
.pg-anchor {
  font-size: 1pt;
  line-height: 1pt;
  color: #ffffff;
  height: 1pt;
  margin-bottom: -1pt;
  display: block;
}

/* =========================================================================
   COVER PAGE (CLEAN TECHNICAL REFERENCE DESIGN, NO TRADE-DRESS COVER)
   ========================================================================= */
.cover-page {
  width: 100%;
  height: 100vh;
  min-height: 9.18in;
  position: relative;
  background: #ffffff;
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  overflow: hidden;
  break-after: page;
}
.cover-top-bar {
  height: 0.44in;
  background: #1E231A;
  border-bottom: 3pt solid #D2FF00;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 0.58in;
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 7.5pt;
  font-weight: 700;
  letter-spacing: 0.14em;
  color: #F4F4EE;
  text-transform: uppercase;
}
.cover-title-band {
  background: #F7F8F5;
  color: #1c1c1e;
  border-left: 4pt solid #1E231A;
  margin: 0.5in 0.58in 0.2in;
  padding: 0.34in 0.42in;
}
.cover-kicker {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 8.5pt;
  font-weight: 700;
  letter-spacing: 0.14em;
  text-transform: uppercase;
  color: #3f4a36;
  margin-bottom: 8pt;
}
.cover-title {
  font-family: Georgia, "Iowan Old Style", serif;
  font-size: 27pt;
  font-weight: 700;
  line-height: 1.12;
  letter-spacing: -0.015em;
  color: #1c1c1e;
  margin: 0 0 10pt 0;
}
.cover-subtitle {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 10.6pt;
  font-weight: 400;
  line-height: 1.42;
  color: #3a3f38;
  margin: 0;
}
.cover-notice {
  margin: 0.12in 0.58in 0.3in;
  padding: 0.22in 0.28in;
  background: #fbfbfd;
  border: 1pt solid #d8dde3;
  border-left: 3.5pt solid #475569;
  border-radius: 0 6pt 6pt 0;
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 8.8pt;
  line-height: 1.48;
  color: #334155;
}
.cover-notice h3 {
  font-size: 8pt;
  letter-spacing: 0.1em;
  text-transform: uppercase;
  color: #1E231A;
  margin: 0 0 6pt 0;
}
.cover-notice p {
  margin: 0 0 6pt 0;
}
.cover-notice p:last-child {
  margin-bottom: 0;
}
.cover-footer {
  height: 0.92in;
  padding: 0 0.58in;
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid #e5e7eb;
}
.cover-author {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 11.5pt;
  font-weight: 600;
  color: #1c1c1e;
}
.cover-edition {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 8pt;
  font-weight: 700;
  letter-spacing: 0.1em;
  text-transform: uppercase;
  color: #1E231A;
  text-align: right;
}
.cover-edition span {
  display: block;
  color: #6e6e73;
  font-weight: 500;
  margin-top: 2pt;
  letter-spacing: 0.04em;
}

/* =========================================================================
   FRONT MATTER PAGES
   ========================================================================= */
.page-break { break-before: page; }

.half-title {
  break-before: page;
  padding-top: 2.3in;
}
.half-title h1 {
  font-size: 23pt;
  line-height: 1.16;
  margin: 0 0 10pt 0;
  color: #1c1c1e;
}
.half-title .sub {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 11.5pt;
  color: #6e6e73;
  margin-bottom: 24pt;
}
.half-title .rule {
  width: 1.2in; height: 3pt; background: #B83B28; margin-bottom: 18pt;
}
.half-title .meta {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 10pt;
  color: #1c1c1e;
}

.colophon-page {
  break-before: page;
  font-size: 8.8pt;
  line-height: 1.5;
  color: #4b5563;
}
.colophon-page h2 {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 11pt;
  text-transform: uppercase;
  letter-spacing: 0.1em;
  color: #B83B28;
  border-bottom: 1px solid #e5e7eb;
  padding-bottom: 5pt;
  margin: 18pt 0 9pt;
}
.colophon-note-box {
  background: #fbfbfd;
  border: 1px solid #e5e7eb;
  border-left: 3pt solid #475569;
  border-radius: 6pt;
  padding: 12pt;
  margin: 12pt 0;
}

/* Table of Contents & List of Figures */
.toc-page { break-before: page; }
.fm-title {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 19pt;
  font-weight: 700;
  color: #1c1c1e;
  border-bottom: 2pt solid #B83B28;
  padding-bottom: 7pt;
  margin: 0 0 16pt 0;
}
.toc-part {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 9pt;
  font-weight: 700;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: #B83B28;
  margin: 13pt 0 4pt;
  display: flex;
  justify-content: space-between;
}
.toc-row {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8pt;
  margin: 3.5pt 0;
  font-size: 9.6pt;
}
.toc-row.ch { font-weight: 700; color: #1c1c1e; margin-top: 6pt; }
.toc-row.sec { font-weight: 400; color: #4b5563; padding-left: 16pt; font-size: 8.8pt; margin: 1.8pt 0; }
.toc-row.fig { font-weight: 400; color: #374151; font-size: 8.8pt; margin: 4.5pt 0; }
.toc-dots {
  flex: 1;
  border-bottom: 1px dotted #cbd5e1;
  margin: 0 4pt;
  min-width: 18pt;
}
.toc-pg {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-variant-numeric: tabular-nums;
  font-size: 8.8pt;
  font-weight: 600;
  color: #1c1c1e;
  flex-shrink: 0;
}

/* =========================================================================
   PART OPENER PAGES
   ========================================================================= */
.part-opener {
  break-before: page;
  break-after: page;
  padding-top: 0.45in;
  display: flex;
  flex-direction: column;
}
.part-num {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 10.5pt;
  font-weight: 700;
  letter-spacing: 0.2em;
  text-transform: uppercase;
  color: #B83B28;
  margin-bottom: 8pt;
}
.part-rule {
  width: 1.1in;
  height: 3pt;
  background: #B83B28;
  margin-bottom: 14pt;
}
.part-title {
  font-family: Georgia, serif;
  font-size: 24pt;
  font-weight: 700;
  line-height: 1.18;
  color: #1c1c1e;
  margin: 0 0 10pt 0;
}
.part-sub {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 10.5pt;
  line-height: 1.5;
  color: #6e6e73;
  margin: 0 0 22pt 0;
  max-width: 5.1in;
}
.part-plate {
  width: 100%;
  border: 1px solid #e5e7eb;
  border-radius: 10pt;
  overflow: hidden;
  box-shadow: 0 4pt 14pt rgba(0,0,0,0.06);
  margin-bottom: 18pt;
}
.part-plate img {
  display: block;
  width: 100%;
  height: auto;
}
.part-chapters-box {
  background: #fbfbfd;
  border: 1px solid #e5e7eb;
  border-radius: 8pt;
  padding: 12pt 16pt;
}
.part-chapters-box h4 {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 8.5pt;
  font-weight: 700;
  letter-spacing: 0.1em;
  text-transform: uppercase;
  color: #6e6e73;
  margin: 0 0 6pt 0;
}
.part-chapters-box ul {
  margin: 0; padding-left: 16pt;
  font-size: 9.2pt;
  color: #374151;
}
.part-chapters-box li { margin: 3pt 0; }

/* =========================================================================
   CHAPTER OPENERS & HEADINGS
   ========================================================================= */
.chapter { break-before: page; }
.ch-header {
  margin-bottom: 16pt;
  padding-bottom: 12pt;
  border-bottom: 1.5pt solid #B83B28;
}
.ch-label {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 9pt;
  font-weight: 700;
  letter-spacing: 0.16em;
  text-transform: uppercase;
  color: #B83B28;
  margin-bottom: 4pt;
}
.ch-title {
  font-family: Georgia, serif;
  font-size: 20.5pt;
  font-weight: 700;
  line-height: 1.18;
  color: #1c1c1e;
  margin: 0 0 10pt 0;
}
.epigraph {
  margin: 8pt 0 0 0;
  padding-left: 12pt;
  border-left: 2pt solid #cbd5e1;
  font-style: italic;
  font-size: 9.2pt;
  color: #4b5563;
}
.epigraph .attr {
  display: block;
  font-style: normal;
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 8.2pt;
  font-weight: 600;
  color: #6e6e73;
  margin-top: 2pt;
}
.ch-summary {
  background: #fbfbfd;
  border: 1px solid #e5e7eb;
  border-radius: 7pt;
  padding: 10pt 13pt;
  margin: 0 0 14pt 0;
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 9pt;
  line-height: 1.48;
  color: #374151;
}

h2.sec-h2 {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 12pt;
  font-weight: 700;
  color: #1c1c1e;
  margin: 14pt 0 5.5pt 0;
  padding-bottom: 2.5pt;
  border-bottom: 0.75pt solid #e5e7eb;
  break-after: avoid;
}
h3.sec-h3 {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 10pt;
  font-weight: 700;
  color: #B83B28;
  margin: 10.5pt 0 4pt 0;
  break-after: avoid;
}

p.body-p {
  margin: 0 0 7pt 0;
  text-align: justify;
  hyphens: auto;
  orphans: 3;
  widows: 3;
}
p.body-p code, li code, td code, .callout code {
  font-family: "SF Mono", Menlo, Consolas, monospace;
  font-size: 7.8pt;
  background: #f3f4f6;
  color: #1e293b;
  padding: 0.6pt 2.8pt;
  border-radius: 2.5pt;
  border: 0.5pt solid #e2e8f0;
}

ul.body-list {
  margin: 3pt 0 8pt 0;
  padding-left: 16pt;
}
ul.body-list li {
  margin: 2.5pt 0;
  text-align: left;
}

/* =========================================================================
   EDITORIAL CALLOUT BOXES
   ========================================================================= */
.callout {
  margin: 9pt 0;
  padding: 8.5pt 11.5pt;
  border-radius: 0 6pt 6pt 0;
  border: 0.75pt solid #e5e7eb;
  border-left-width: 3.2pt;
  break-inside: avoid;
  font-size: 8.6pt;
  line-height: 1.42;
}
.callout-hdr {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 7.9pt;
  font-weight: 700;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  margin-bottom: 4pt;
}
.callout p { margin: 0 0 4.5pt 0; text-align: left; }
.callout p:last-child { margin-bottom: 0; }

.callout-analogy { background: #fffcf5; border-color: #f3e4c3; border-left-color: #C87D1B; }
.callout-analogy .callout-hdr { color: #9a5b0c; }
.callout-clever { background: #f4f9ff; border-color: #cfe3fc; border-left-color: #0071E3; }
.callout-clever .callout-hdr { color: #0058b3; }
.callout-warning { background: #fff7f7; border-color: #f5cdcd; border-left-color: #B83B28; }
.callout-warning .callout-hdr { color: #9c2b1b; }
.callout-note { background: #f8fafc; border-color: #dde3ea; border-left-color: #475569; }
.callout-note .callout-hdr { color: #334155; }

/* =========================================================================
   CODE LISTINGS, EQUATIONS, TABLES & FIGURES
   ========================================================================= */
.code-wrap {
  margin: 8.5pt 0 10pt;
  border: 0.75pt solid #dbe1ea;
  border-radius: 6pt;
  overflow: hidden;
  background: #f8fafc;
}
.code-wrap.short-code { break-inside: avoid; }
.code-cap {
  background: #eef2f7;
  border-bottom: 0.75pt solid #dbe1ea;
  padding: 4pt 9pt;
  display: flex;
  justify-content: space-between;
  align-items: center;
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 7.8pt;
  font-weight: 600;
  color: #334155;
  break-after: avoid;
}
.code-lang {
  font-family: "SF Mono", Menlo, monospace;
  font-size: 7pt;
  text-transform: uppercase;
  letter-spacing: 0.08em;
  color: #0071E3;
  background: #ffffff;
  padding: 0.8pt 4.5pt;
  border-radius: 3.5pt;
  border: 0.5pt solid #cbd5e1;
}
pre.code-pre {
  margin: 0;
  padding: 7pt 9pt;
  font-family: "SF Mono", Menlo, Consolas, monospace;
  font-size: 6.9pt;
  line-height: 1.37;
  color: #1e293b;
  white-space: pre-wrap;
  word-break: break-word;
  overflow-x: hidden;
}
.ck-kw   { color: #9c2b1b; font-weight: 700; }
.ck-ty   { color: #0058b3; font-weight: 600; }
.ck-str  { color: #166534; }
.ck-num  { color: #9a5b0c; }
.ck-com  { color: #64748b; font-style: italic; }
.ck-attr { color: #6d28d9; }

.eq-box {
  margin: 8.5pt 0;
  padding: 8pt 12pt;
  background: #fbfbfd;
  border: 0.75pt solid #e2e8f0;
  border-radius: 6pt;
  text-align: center;
  break-inside: avoid;
}
.eq-formula {
  font-family: Georgia, "Times New Roman", serif;
  font-size: 9.8pt;
  color: #111827;
  line-height: 1.45;
}
.eq-legend {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 7.8pt;
  color: #6e6e73;
  margin-top: 4pt;
}

.tbl-wrap {
  margin: 9pt 0 10.5pt;
}
.tbl-wrap.short-tbl { break-inside: avoid; }
.tbl-cap {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 8pt;
  font-weight: 700;
  color: #334155;
  margin-bottom: 3.5pt;
  break-after: avoid;
}
table.book-tbl {
  width: 100%;
  border-collapse: collapse;
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 7.5pt;
  line-height: 1.33;
}
table.book-tbl thead { display: table-header-group; }
table.book-tbl tr { break-inside: avoid; }
table.book-tbl thead th {
  background: #1e293b;
  color: #ffffff;
  font-weight: 600;
  text-align: left;
  padding: 4.5pt 6pt;
  border: 0.5pt solid #1e293b;
}
table.book-tbl tbody td {
  padding: 4pt 6pt;
  border: 0.5pt solid #e2e8f0;
  vertical-align: top;
  color: #1f2937;
}
table.book-tbl tbody tr:nth-child(even) td {
  background: #f8fafc;
}

.fig-wrap {
  margin: 10pt 0 11pt;
  text-align: center;
  break-inside: avoid;
}
.fig-frame {
  border: 0.75pt solid #e5e7eb;
  border-radius: 7pt;
  padding: 5pt;
  background: #ffffff;
  box-shadow: 0 2pt 8pt rgba(0,0,0,0.04);
}
.fig-frame img {
  display: block;
  width: 100%;
  height: auto;
  max-height: 3.9in;
  object-fit: contain;
  margin: 0 auto;
}
.fig-wrap.plate .fig-frame {
  padding: 3pt;
}
.fig-cap {
  font-family: -apple-system, BlinkMacSystemFont, "Helvetica Neue", Arial, sans-serif;
  font-size: 8.2pt;
  line-height: 1.4;
  color: #4b5563;
  margin-top: 6pt;
  text-align: left;
}
.fig-cap strong { color: #1c1c1e; }

/* =========================================================================
   WARM LITERARY TYPOGRAPHY OVERRIDES
   Iowan Old Style (the Apple Books reading face) for all reading text,
   Seravek (a soft humanist sans) for small supporting labels, Menlo for code.
   Replaces the cold Helvetica / system-UI look with a real book feel.
   ========================================================================= */
html, body {
  font-family: "Iowan Old Style", "Charter", "Palatino", Georgia, serif;
  font-size: 9.2pt;
  line-height: 1.5;
  color: #2b2724;
  font-kerning: normal;
  font-feature-settings: "kern" 1, "liga" 1;
  text-rendering: optimizeLegibility;
}

/* Supporting sans: soft humanist instead of system UI */
.cover-top-bar, .cover-kicker, .cover-edition, .toc-pg, .part-num,
.part-chapters-box h4, .toc-part, .colophon-page h2, .code-cap,
.eq-legend, .tbl-cap, table.book-tbl, .fig-cap, .callout-hdr {
  font-family: "Seravek", "Gill Sans", "Avenir Next", sans-serif;
}

/* Cover */
.cover-title { font-family: "Iowan Old Style", Georgia, serif; letter-spacing: -0.005em; }
.cover-subtitle { font-family: "Iowan Old Style", Georgia, serif; font-style: italic; font-size: 11pt; }
.cover-author { font-family: "Iowan Old Style", Georgia, serif; font-weight: 600; font-size: 13.5pt; }
.half-title .sub, .half-title .meta { font-family: "Iowan Old Style", Georgia, serif; font-style: italic; }

/* Front matter titles read like a book, not a dashboard */
.fm-title {
  font-family: "Iowan Old Style", Georgia, serif;
  font-weight: 700;
  font-size: 21pt;
  letter-spacing: -0.005em;
  border-bottom-width: 1pt;
}
.toc-part { letter-spacing: 0.1em; font-weight: 600; font-size: 8.4pt; }
.toc-row { font-size: 9.8pt; }
.toc-row.sec { font-size: 9pt; color: #5a524b; }
.toc-pg { font-family: "Iowan Old Style", Georgia, serif; font-weight: 400; font-size: 9.2pt; }
.colophon-page h2 { font-weight: 600; letter-spacing: 0.1em; font-size: 9.5pt; }
.colophon-page { font-size: 9.2pt; color: #4a443f; }

/* Part openers */
.part-num { letter-spacing: 0.18em; font-weight: 600; }
.part-title { font-family: "Iowan Old Style", Georgia, serif; font-size: 26pt; letter-spacing: -0.005em; }
.part-sub { font-family: "Iowan Old Style", Georgia, serif; font-style: italic; font-size: 11pt; color: #5a524b; }
.part-chapters-box h4 { font-weight: 600; }
.part-chapters-box ul { font-size: 9.6pt; }

/* Chapter openers: italic small-caps kicker + big bookish title */
.ch-label {
  font-family: "Iowan Old Style", Georgia, serif;
  font-weight: 400;
  font-style: italic;
  font-size: 12pt;
  letter-spacing: 0.01em;
  text-transform: none;
  margin-bottom: 2pt;
}
.ch-title {
  font-family: "Iowan Old Style", Georgia, serif;
  font-size: 23pt;
  line-height: 1.14;
  letter-spacing: -0.008em;
}
.epigraph { font-size: 9.6pt; color: #5a524b; border-left-color: #e2d6c4; }
.epigraph .attr {
  font-family: "Iowan Old Style", Georgia, serif;
  font-weight: 400;
  font-style: normal;
  font-variant: small-caps;
  letter-spacing: 0.04em;
  font-size: 9pt;
}
.ch-summary {
  font-family: "Iowan Old Style", Georgia, serif;
  font-style: italic;
  font-size: 9.3pt;
  line-height: 1.5;
  color: #4a443f;
  background: #fbf8f3;
  border-color: #eee5d8;
}

/* Section headings in the reading face */
h2.sec-h2 {
  font-family: "Iowan Old Style", Georgia, serif;
  font-size: 13.5pt;
  font-weight: 700;
  letter-spacing: -0.003em;
  color: #231f1c;
  border-bottom: none;
  padding-bottom: 0;
  margin: 17pt 0 6pt 0;
}
h3.sec-h3 {
  font-family: "Iowan Old Style", Georgia, serif;
  font-size: 11pt;
  font-weight: 600;
  font-style: italic;
  color: #9c3322;
  margin: 12pt 0 4pt 0;
}

/* Gentle inline code: warm tint, no hard boxes */
p.body-p code, li code, td code, .callout code {
  font-family: Menlo, "SF Mono", monospace;
  font-size: 0.82em;
  background: #f5f0e8;
  color: #4a3527;
  border: none;
  padding: 0.4pt 2.4pt;
  border-radius: 2pt;
}
ul.body-list li { margin: 3pt 0; }

/* Callouts read as prose with a soft small label */
.callout {
  font-family: "Iowan Old Style", Georgia, serif;
  font-size: 8.8pt;
  line-height: 1.46;
}
.callout-hdr {
  font-weight: 600;
  letter-spacing: 0.07em;
  font-size: 7.8pt;
}

/* Code blocks */
.code-cap { font-weight: 500; font-size: 8pt; color: #4a443f; }
.code-lang { font-family: "Seravek", "Gill Sans", sans-serif; letter-spacing: 0.06em; font-weight: 600; }
pre.code-pre { font-family: Menlo, "SF Mono", monospace; }

/* Equations and figures */
.eq-formula { font-family: "Iowan Old Style", Georgia, serif; font-size: 10.2pt; }
.eq-legend { font-size: 8pt; }
.tbl-cap { font-weight: 600; font-size: 8.3pt; }
table.book-tbl { font-size: 7.8pt; }
.fig-cap { font-size: 8.4pt; color: #5a524b; }
"""


# =============================================================================
# FRONT MATTER BUILDER
# =============================================================================

def render_front_matter(chapters: list, page_map: dict, figures: list) -> str:
    # Build TOC HTML
    toc_rows = []
    seen_parts = set()
    for ch in chapters:
        part_id = f"part-{ch['part']}"
        if ch["part"] not in seen_parts:
            seen_parts.add(ch["part"])
            pg = page_map.get(part_id, "...")
            lbl = f"PART {roman(ch['part']).upper()}: {ch['part_title']}" if ch["part"] <= 4 else ch["part_title"].upper()
            toc_rows.append(f'<div class="toc-part"><span>{html.escape(lbl)}</span><span class="toc-pg">{pg}</span></div>')

        ch_id = f"ch-{ch['number']}"
        ch_prefix = f"Chapter {ch['number']}." if isinstance(ch["number"], int) else f"Appendix {ch['number']}."
        pg = page_map.get(ch_id, "...")
        toc_rows.append(
            f'<div class="toc-row ch"><span>{html.escape(ch_prefix)} {html.escape(ch["title"])}</span>'
            f'<span class="toc-dots"></span><span class="toc-pg">{pg}</span></div>'
        )
        # List H2 sections inside chapters (keep compact for Appendices)
        if isinstance(ch["number"], int):
            sec_idx = 0
            for blk in ch["blocks"]:
                if blk[0] == "h2":
                    sec_idx += 1
                    sec_id = f"{ch_id}-s{sec_idx}"
                    spg = page_map.get(sec_id, "...")
                    toc_rows.append(
                        f'<div class="toc-row sec"><span>{html.escape(blk[1])}</span>'
                        f'<span class="toc-dots"></span><span class="toc-pg">{spg}</span></div>'
                    )

    fig_rows = []
    for fid, caption in figures:
        fpg = page_map.get(fid, "...")
        fig_rows.append(
            f'<div class="toc-row fig"><span>{inline_md(caption)}</span>'
            f'<span class="toc-dots"></span><span class="toc-pg">{fpg}</span></div>'
        )

    return f"""
<!-- 1. COVER PAGE -->
<section class="cover-page">
  <span class="pg-anchor">@@PG:cover@@</span>
  <div class="cover-top-bar">
    <span>S3-HIVE TECHNICAL REFERENCE</span>
    <span>AI-ASSISTED DRAFT · PURE RUST</span>
  </div>
  <div class="cover-title-band">
    <div class="cover-kicker">Architecture, Erasure Coding, Cryptography &amp; Verification</div>
    <h1 class="cover-title">S3-Hive Technical Reference</h1>
    <p class="cover-subtitle">AI-Assisted Engineering Guide to Reed-Solomon Swarms, Zero-Knowledge Privacy, Adaptive Storage, and Native Rust Clients</p>
  </div>
  <div class="cover-notice">
    <h3>AI Attribution &amp; Non-Affiliation Notice</h3>
    <p><strong>AI-Assisted Work:</strong> Most of the S3-Hive codebase, diagrams, and explanatory prose in this technical reference were generated with AI coding tools under human high-level architectural direction, then verified against automated unit tests, live S3 client suites (<code>aws</code>, <code>rclone</code>, <code>restic</code>), fault-injection scripts, and a deterministic 224-node simulator.</p>
    <p><strong>Independent Open-Source Project:</strong> S3-Hive is an experimental MIT-licensed project. It is not affiliated with, endorsed by, or sponsored by Amazon Web Services, Apple, Cloudflare, Backblaze, or any other third-party vendor referenced for compatibility.</p>
  </div>
  <div class="cover-footer">
    <div class="cover-author">S3-Hive Contributors (AI-Assisted)</div>
    <div class="cover-edition">OPEN-SOURCE TECHNICAL DRAFT<span>MIT License · 2026</span></div>
  </div>
</section>

<!-- 2. HALF-TITLE PAGE -->
<section class="half-title">
  <span class="pg-anchor">@@PG:halftitle@@</span>
  <div class="rule"></div>
  <h1>S3-Hive Technical Reference</h1>
  <div class="sub">AI-Assisted Engineering Guide to Architecture, Erasure Coding, Cryptography, and Peer-to-Peer Storage in Pure Rust</div>
  <div class="meta"><strong>S3-Hive Contributors (AI-Assisted)</strong><br/>Open-Source Technical Reference · MIT License</div>
</section>

<!-- 3. ATTRIBUTION & PUBLICATION NOTES -->
<section class="colophon-page">
  <span class="pg-anchor">@@PG:colophon@@</span>
  <h2 style="margin-top:0">AI Attribution &amp; Publication Notes</h2>
  <p><strong>S3-Hive Technical Reference (AI-Assisted Draft)</strong><br/>
  Prepared by S3-Hive Contributors (AI-Assisted), 2026.</p>
  <p>Every architecture diagram, cryptographic derivation, durability calculation, protocol wire layout, and Rust listing in this document corresponds directly to the open-source <strong>S3-Hive</strong> workspace (<code>crates/s3-fly-core</code> through <code>crates/s3-hive</code>) and <code>PROTOCOL.md</code>.</p>
  <p>Typeset on 7 &times; 9.1875 inch trim. Architecture diagrams are stored as editable Excalidraw v2 scenes (<code>docs/diagrams/*.excalidraw</code>) alongside vector SVGs and telemetry charts generated by <code>docs/book/generate_charts.py</code>.</p>

  <h2>AI Disclosure, Verification &amp; Non-Affiliation</h2>
  <div class="colophon-note-box">
    <p style="margin:0 0 6pt 0"><strong>Transparent AI Authorship:</strong> Most of the implementation, documentation, diagrams, and explanatory prose in S3-Hive were produced with AI coding tools guided by human engineering oversight. Do not treat this draft as a peer-reviewed academic monograph or a certified security specification.</p>
    <p style="margin:0 0 6pt 0"><strong>How Claims Are Verified:</strong> Behavioral claims in this reference can be checked locally against 78 automated unit and HTTP integration tests (<code>cargo test --locked</code>), real AWS CLI / Rclone / Restic compatibility tests (<code>scripts/s3_compat_suite.sh</code>), live node-kill and shard-corruption checks (<code>scripts/bench_and_chaos.sh</code>), and the 224-node deterministic simulator (<code>crates/s3-fly-sim</code>).</p>
    <p style="margin:0"><strong>Non-Affiliation:</strong> References to Amazon S3, AWS SigV4, Cloudflare R2, Backblaze B2, MinIO, Restic, Rclone, Nextcloud, Immich, Apple, and Android describe technical compatibility only and imply no endorsement or affiliation.</p>
  </div>

  <h2>How to Read This Reference</h2>
  <p>Every section introduces a plain-English mental model before walking through the data structures, equations, and Rust code in the repository. Callout boxes highlight everyday analogies (amber), implementation details (blue), security boundaries and known limitations (crimson), and cross-references (slate).</p>
</section>

<!-- 4. PREFACE -->
<section class="chapter" style="break-before:page">
  <span class="pg-anchor">@@PG:preface@@</span>
  <div class="ch-header">
    <div class="ch-label">Overview</div>
    <h1 class="ch-title">Leaderless, S3-Compatible Object Storage Across Owned Hardware</h1>
  </div>
  <p class="body-p">Saving your files today usually leaves you with two bad choices. Option one is renting space from a giant cloud provider like Amazon S3, iCloud, or Google Drive. Your files stay safe and easy to reach, but you pay monthly rent forever, hand over your metadata, and trust someone else's servers with decades of family photos and private documents. Option two is buying an external USB drive or a single home NAS box. It's private and cheap right up until a spilled coffee, a dead drive controller, silent disk corruption, or a ransomware bug wipes everything out in one afternoon.</p>
  <p class="body-p">This book walks you through <strong>S3-Hive</strong>, a 100% pure-Rust object store built to give you a third option. Instead of relying on a single fragile leader server or a team of datacenter operators, S3-Hive works like a living beehive spread across the real machines people already own: MacBooks, Mac Studios, Linux NAS boxes, iPhones, and optional penny-per-gigabyte encrypted cloud buckets.</p>

  <h2 class="sec-h2">Who Should Read This Book</h2>
  <p class="body-p">This book is written for two groups of readers at the same time. If you're a curious builder or a less-technical reader who just wants to understand how modern cloud storage, encryption, and self-healing systems actually work, you can follow every chapter's stories, analogies, and visual diagrams without getting stuck on jargon. And if you're a systems engineer or Rust developer, you won't miss a single detail: every chapter goes straight down to the real structs, byte layouts, probability proofs, and working code from the repository.</p>

  <h2 class="sec-h2">How This Book Is Organized</h2>
  <ul class="body-list">
    <li><strong>Part I: Foundations of a Living Storage Organism (Chapters 1 to 4).</strong> Explains why leaderless hives work, how 4 MiB striped Reed-Solomon coding lets you skip straight to minute 28 of a 4K video, why naive durability math can fool you when laptops sleep, and how S3-Hive keeps disks safe through power cuts using <code>fsync</code>, ACID <code>redb</code>, and Hybrid Logical Clocks.</li>
    <li><strong>Part II: Zero-Knowledge Cryptography &amp; Peer-to-Peer Swarms (Chapters 5 to 8).</strong> Covers the three strict privacy lanes (Common, Private Vault, and Local Only), 16-word Argon2id recovery keys, instant key rotation when a device is revoked, peer-to-peer <code>iroh</code> QUIC connections that punch through home routers, and zero-knowledge S3 Cloud Witnesses that keep your files online while laptops sleep.</li>
    <li><strong>Part III: Biological Intelligence, Hardware Empathy &amp; Self-Healing (Chapters 9 to 12).</strong> Shows how pheromone-weighted placement and hedged reads cancel slow peers mid-flight, how live OS probes move files off aging or worn-out drives before they fail, how the immune system stops bit-rot and ransomware delete storms, and how a small UCB1 bandit tunes settings safely with automatic rollbacks.</li>
    <li><strong>Part IV &amp; Appendices (Chapters 13 to 15, Appendices A to D).</strong> Walks through Dropbox-style 3-way local folder sync that never loses offline edits, full AWS S3 XML compatibility for <code>aws s3</code>, <code>restic</code>, and <code>rclone</code>, a 60 FPS Apple Metal desktop UI in Rust + GPUI, the S3-Hive v3 adaptive architecture (availability-aware placement, Local Reconstruction Codes, FastCDC dedup, constrained optimization, WORM snapshots, and the 224-node deterministic simulation lab), plus complete API references, Docker chaos labs, threat tables, and a plain-English glossary.</li>
  </ul>

  <div class="callout callout-note">
    <div class="callout-hdr">Companion Repository &amp; Live 5-Node Docker Lab</div>
    <p>Every Rust crate, editable Excalidraw diagram (<code>docs/diagrams/*.excalidraw</code>), animated visual, and 22-check Docker chaos test suite lives right in the S3-Hive repository. You can spin up a live 5-node cluster in seconds with <code>docker compose up -d --build</code>, or open the native Apple Metal desktop app with <code>cargo run -p s3-fly-desktop</code>.</p>
  </div>
</section>

<!-- 5. TABLE OF CONTENTS -->
<section class="toc-page">
  <span class="pg-anchor">@@PG:toc@@</span>
  <h1 class="fm-title">Table of Contents</h1>
  {''.join(toc_rows)}
</section>

<!-- 6. LIST OF FIGURES -->
<section class="toc-page">
  <span class="pg-anchor">@@PG:lof@@</span>
  <h1 class="fm-title">List of Figures &amp; Architecture Diagrams</h1>
  <p class="body-p" style="font-size:8.8pt;color:#6e6e73;margin-bottom:12pt">Every realistic-hardware architecture diagram in this book is also supplied as an editable Excalidraw v2 scene in <code>docs/diagrams/</code> alongside crisp vector SVGs and animated visuals.</p>
  {''.join(fig_rows)}
</section>
"""


# =============================================================================
# CHAPTER & BLOCK RENDERER
# =============================================================================

def render_block(blk, ch_id: str, counters: dict, figures: list) -> str:
    kind = blk[0]
    if kind == "h2":
        counters["h2"] += 1
        sec_id = f"{ch_id}-s{counters['h2']}"
        return f'<span class="pg-anchor">@@PG:{sec_id}@@</span><h2 class="sec-h2">{inline_md(blk[1])}</h2>'
    if kind == "h3":
        return f'<h3 class="sec-h3">{inline_md(blk[1])}</h3>'
    if kind == "p":
        return f'<p class="body-p">{inline_md(blk[1])}</p>'
    if kind == "list":
        items = "".join(f"<li>{inline_md(it)}</li>" for it in blk[1])
        return f'<ul class="body-list">{items}</ul>'
    if kind == "callout":
        _, ctype, ctitle, cbody = blk
        label_map = {
            "analogy": "Real-World Analogy",
            "clever": "Clever Engineering",
            "warning": "Security & Failure Boundary",
            "note": "Engineering Note",
        }
        badge = label_map.get(ctype, "Note")
        paras = "".join(f"<p>{inline_md(par.strip())}</p>" for par in cbody.split("\n\n") if par.strip())
        return (
            f'<div class="callout callout-{ctype}">'
            f'<div class="callout-hdr">{badge}: {html.escape(ctitle)}</div>'
            f'{paras}</div>'
        )
    if kind == "code":
        _, lang, cap, src = blk
        hl = highlight_code(lang, src)
        short_cls = " short-code" if src.count("\n") <= 24 else ""
        return (
            f'<div class="code-wrap{short_cls}">'
            f'<div class="code-cap"><span>{inline_md(cap)}</span><span class="code-lang">{html.escape(lang)}</span></div>'
            f'<pre class="code-pre">{hl}</pre></div>'
        )
    if kind == "equation":
        _, formula_html, legend = blk
        leg = f'<div class="eq-legend">{inline_md(legend)}</div>' if legend else ""
        return f'<div class="eq-box"><div class="eq-formula">{formula_html}</div>{leg}</div>'
    if kind == "table":
        _, cap, headers, rows = blk
        ths = "".join(f"<th>{inline_md(h)}</th>" for h in headers)
        trs = []
        for r in rows:
            tds = "".join(f"<td>{inline_md(str(c))}</td>" for c in r)
            trs.append(f"<tr>{tds}</tr>")
        short_cls = " short-tbl" if len(rows) <= 8 else ""
        return (
            f'<div class="tbl-wrap{short_cls}">'
            f'<div class="tbl-cap">{inline_md(cap)}</div>'
            f'<table class="book-tbl"><thead><tr>{ths}</tr></thead>'
            f'<tbody>{"".join(trs)}</tbody></table></div>'
        )
    if kind == "figure":
        _, rel_path, caption, style = blk
        counters["fig"] += 1
        fid = f"fig-{counters['fig']:02d}"
        figures.append((fid, caption))
        # Split "Figure X-Y: rest" for bold prefix
        if ":" in caption:
            pre, rest = caption.split(":", 1)
            cap_html = f"<strong>{html.escape(pre)}:</strong> {inline_md(rest.strip())}"
        else:
            cap_html = inline_md(caption)
        return (
            f'<figure class="fig-wrap {style}">'
            f'<span class="pg-anchor">@@PG:{fid}@@</span>'
            f'<div class="fig-frame"><img src="{html.escape(rel_path)}" alt="{html.escape(caption)}" /></div>'
            f'<figcaption class="fig-cap">{cap_html}</figcaption></figure>'
        )
    raise ValueError(f"Unknown block kind: {kind}")


def build_html(chapters: list, page_map: dict) -> tuple[str, list]:
    figures = []
    global_counters = {"fig": 0}
    parts_chapters = {}
    for ch in chapters:
        parts_chapters.setdefault(ch["part"], []).append(ch)

    body_chunks = []
    seen_parts = set()

    for ch in chapters:
        part_num = ch["part"]
        if part_num not in seen_parts:
            seen_parts.add(part_num)
            p_id = f"part-{part_num}"
            p_lbl = f"PART {roman(part_num).upper()}" if part_num <= 4 else "APPENDICES"
            plate_html = ""
            if ch.get("part_plate"):
                global_counters["fig"] += 1
                pfid = f"fig-{global_counters['fig']:02d}"
                pcap = f"Part {roman(part_num).upper()} Plate: {ch['part_title']}"
                figures.append((pfid, pcap))
                plate_html = (
                    f'<span class="pg-anchor">@@PG:{pfid}@@</span>'
                    f'<div class="part-plate"><img src="{html.escape(ch["part_plate"])}" alt="{html.escape(pcap)}" /></div>'
                )
            ch_list = "".join(
                f'<li><strong>{"Chapter " + str(c["number"]) if isinstance(c["number"], int) else "Appendix " + str(c["number"])}:</strong> {html.escape(c["title"])}</li>'
                for c in parts_chapters[part_num]
            )
            body_chunks.append(f"""
<section class="part-opener">
  <span class="pg-anchor">@@PG:{p_id}@@</span>
  <div class="part-num">{p_lbl}</div>
  <div class="part-rule"></div>
  <h1 class="part-title">{html.escape(ch["part_title"])}</h1>
  <p class="part-sub">{html.escape(ch.get("part_subtitle", ""))}</p>
  {plate_html}
  <div class="part-chapters-box">
    <h4>In This Part</h4>
    <ul>{ch_list}</ul>
  </div>
</section>
""")

        ch_id = f"ch-{ch['number']}"
        ch_lbl = f"Chapter {ch['number']}" if isinstance(ch["number"], int) else f"Appendix {ch['number']}"
        ep_html = ""
        if ch.get("epigraph"):
            q, attr = ch["epigraph"]
            ep_html = f'<blockquote class="epigraph">&ldquo;{html.escape(q)}&rdquo;<span class="attr">{html.escape(attr)}</span></blockquote>'
        sum_html = f'<div class="ch-summary">{inline_md(ch["summary"])}</div>' if ch.get("summary") else ""

        counters = {"h2": 0, "fig": global_counters["fig"]}
        rendered_blocks = []
        for blk in ch["blocks"]:
            rendered_blocks.append(render_block(blk, ch_id, counters, figures))
        global_counters["fig"] = counters["fig"]

        body_chunks.append(f"""
<article class="chapter">
  <span class="pg-anchor">@@PG:{ch_id}@@</span>
  <header class="ch-header">
    <div class="ch-label">{ch_lbl}</div>
    <h1 class="ch-title">{html.escape(ch["title"])}</h1>
    {ep_html}
  </header>
  {sum_html}
  {''.join(rendered_blocks)}
</article>
""")

    front_html = render_front_matter(chapters, page_map, figures)
    full_html = f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<title>Designing Bio-Distributed Object Storage: Inside S3-Hive</title>
<style>{BOOK_CSS}</style>
</head>
<body>
{front_html}
{''.join(body_chunks)}
</body>
</html>
"""
    return full_html, figures


# =============================================================================
# 2-PASS CHROME HEADLESS + PYMUPDF BOOK COMPILER
# =============================================================================

def chrome_print_pdf(html_file: Path, pdf_out: Path):
    cmd = [
        CHROME_BIN,
        "--headless=new",
        "--no-sandbox",
        "--disable-gpu",
        "--user-data-dir=/tmp/chrome-s3hive-book",
        "--no-pdf-header-footer",
        f"--print-to-pdf={pdf_out}",
        f"file://{html_file.resolve()}",
    ]
    res = subprocess.run(cmd, capture_output=True, text=True)
    if res.returncode != 0 or not pdf_out.exists():
        raise RuntimeError(f"Chrome PDF build failed ({res.returncode}):\n{res.stderr[:800]}")


def scan_anchors(pdf_path: Path) -> tuple[dict, int]:
    """Scan rendered PDF for invisible @@PG:<id>@@ anchor tags and compute Arabic page numbers."""
    doc = fitz.open(pdf_path)
    raw_pages = {}
    anchor_re = re.compile(r"@@PG:([A-Za-z0-9_-]+)@@")
    for pno in range(doc.page_count):
        txt = doc[pno].get_text("text")
        for m in anchor_re.finditer(txt):
            aid = m.group(1)
            if aid not in raw_pages:
                raw_pages[aid] = pno + 1  # 1-based physical PDF page
    total = doc.page_count
    doc.close()

    # Arabic page 1 starts at Part I opener (`part-1`)
    body_start = raw_pages.get("part-1", 1)
    display_map = {}
    for aid, phys in raw_pages.items():
        if phys < body_start:
            display_map[aid] = roman(phys)
        else:
            display_map[aid] = str(phys - body_start + 1)
    return raw_pages, display_map, body_start, total


def stamp_headers_and_bookmarks(raw_pdf: Path, final_pdf: Path, chapters: list,
                                raw_pages: dict, body_start: int):
    """Stamp running headers, page numbers & clickable PDF outline."""
    doc = fitz.open(raw_pdf)

    # Identify pages that suppress headers (cover, half-title, colophon, part openers, chapter openers)
    no_header_pages = set()
    for k in ("cover", "halftitle", "colophon", "toc", "lof", "preface"):
        if k in raw_pages:
            no_header_pages.add(raw_pages[k])
    for ch in chapters:
        for k in (f"part-{ch['part']}", f"ch-{ch['number']}"):
            if k in raw_pages:
                no_header_pages.add(raw_pages[k])

    # Build sorted chapter spans so every page knows its running chapter title
    ch_spans = []
    for ch in chapters:
        cid = f"ch-{ch['number']}"
        if cid in raw_pages:
            prefix = f"Chapter {ch['number']}." if isinstance(ch["number"], int) else f"Appendix {ch['number']}."
            ch_spans.append((raw_pages[cid], f"{prefix} {ch['title']}"))
    ch_spans.sort()

    def current_chapter_for(phys_page: int) -> str:
        cur = "S3-Hive Technical Reference (AI-Assisted Draft)"
        for start_p, title in ch_spans:
            if phys_page >= start_p:
                cur = title
            else:
                break
        return cur

    # Stamp running headers & page numbers cleanly
    # Use the same warm reading face (Iowan Old Style) for running heads & folios
    iowan_path = "/System/Library/Fonts/Supplemental/Iowan Old Style.ttc"
    hdr_font = None
    if os.path.exists(iowan_path):
        try:
            hdr_font = fitz.Font(fontfile=iowan_path)
        except Exception:
            hdr_font = None

    def _tlen(txt, size):
        if hdr_font is not None:
            return hdr_font.text_length(txt, fontsize=size)
        return fitz.get_text_length(txt, fontname="tiro", fontsize=size)

    for pno in range(doc.page_count):
        phys = pno + 1
        page = doc[pno]
        W, H = page.rect.width, page.rect.height
        if hdr_font is not None:
            page.insert_font(fontname="iowan", fontfile=iowan_path)
            FN = "iowan"
        else:
            FN = "tiro"

        # Skip Cover & Half-Title completely
        if phys in (raw_pages.get("cover", 1), raw_pages.get("halftitle", 2)):
            continue

        is_body = phys >= body_start
        pg_label = str(phys - body_start + 1) if is_body else roman(phys)
        is_right = (phys % 2 == 1)

        # Running header on normal interior pages
        if phys not in no_header_pages:
            hdr_y = 26.0
            left_x = 52.0
            right_x = W - 45.0
            if is_body:
                hdr_txt = current_chapter_for(phys) if is_right else "S3-Hive Technical Reference (AI-Assisted Draft)"
            else:
                hdr_txt = "Overview & Contents"
            if len(hdr_txt) > 58:
                hdr_txt = hdr_txt[:54].rstrip() + "..."

            if is_right:
                # Right (recto): Chapter title left-aligned, page number right-aligned
                page.insert_text((left_x, hdr_y), hdr_txt, fontsize=8.4, fontname=FN, color=(0.42, 0.43, 0.46))
                tw = _tlen(pg_label, 9)
                page.insert_text((right_x - tw, hdr_y), pg_label, fontsize=9, fontname=FN, color=(0.12, 0.12, 0.13))
            else:
                # Left (verso): Page number left-aligned, book title right-aligned
                page.insert_text((left_x, hdr_y), pg_label, fontsize=9, fontname=FN, color=(0.12, 0.12, 0.13))
                tw = _tlen(hdr_txt, 8.4)
                page.insert_text((right_x - tw, hdr_y), hdr_txt, fontsize=8.4, fontname=FN, color=(0.42, 0.43, 0.46))

            # Hairline rule under header
            page.draw_line((left_x, hdr_y + 5.5), (right_x, hdr_y + 5.5), color=(0.86, 0.88, 0.90), width=0.5)
        else:
            # On Chapter / Preface / TOC / LOF openers (not Part dividers or Colophon), place subtle centered bottom folio
            is_part_div = any(raw_pages.get(f"part-{c['part']}") == phys for c in chapters)
            if not is_part_div and phys != raw_pages.get("colophon"):
                tw = _tlen(pg_label, 9)
                page.insert_text(((W - tw) / 2, H - 28.0), pg_label, fontsize=9, fontname=FN, color=(0.35, 0.36, 0.40))

    # Build hierarchical clickable PDF Outline (Bookmarks)
    toc = []
    if "preface" in raw_pages:
        toc.append([1, "Overview", raw_pages["preface"]])
    if "toc" in raw_pages:
        toc.append([1, "Table of Contents", raw_pages["toc"]])
    if "lof" in raw_pages:
        toc.append([1, "List of Figures & Architecture Diagrams", raw_pages["lof"]])

    seen_parts = set()
    for ch in chapters:
        p = ch["part"]
        if p not in seen_parts:
            seen_parts.add(p)
            plbl = f"Part {roman(p).upper()}: {ch['part_title']}" if p <= 4 else ch["part_title"]
            if f"part-{p}" in raw_pages:
                toc.append([1, plbl, raw_pages[f"part-{p}"]])
        cid = f"ch-{ch['number']}"
        if cid in raw_pages:
            clbl = f"Chapter {ch['number']}: {ch['title']}" if isinstance(ch["number"], int) else f"Appendix {ch['number']}: {ch['title']}"
            toc.append([2, clbl, raw_pages[cid]])
            if isinstance(ch["number"], int):
                si = 0
                for blk in ch["blocks"]:
                    if blk[0] == "h2":
                        si += 1
                        sid = f"{cid}-s{si}"
                        if sid in raw_pages:
                            toc.append([3, blk[1], raw_pages[sid]])

    doc.set_toc(toc)
    doc.set_metadata({
        "title": "S3-Hive Technical Reference (AI-Assisted Draft)",
        "author": "S3-Hive Contributors (AI-Assisted)",
        "subject": "Reed-Solomon Erasure Coding, Zero-Knowledge P2P Storage, Adaptive Immunity & Rust GPUI",
        "keywords": "S3, Rust, Reed-Solomon, Distributed Storage, iroh, QUIC, Argon2id, GPUI",
        "creator": "S3-Hive Technical Reference Pipeline (Chrome + PyMuPDF)",
    })
    doc.save(final_pdf, deflate=True, garbage=4)
    total = doc.page_count
    doc.close()
    return total


def main():
    chapters = get_part1() + get_part2() + get_part3() + get_part4()
    print(f"Loaded {len(chapters)} chapters/appendices.")

    # PASS 1: Render with placeholder TOC page numbers
    html1, figures = build_html(chapters, {})
    HTML_PATH.write_text(html1, encoding="utf-8")
    pass1_pdf = Path("/tmp/s3hive_book_pass1.pdf")
    print("Pass 1: Rendering PDF via Chrome headless to measure exact pagination...")
    chrome_print_pdf(HTML_PATH, pass1_pdf)
    raw_pages, display_map, body_start, total1 = scan_anchors(pass1_pdf)
    print(f"  Pass 1 measured {total1} total pages ({len(raw_pages)} anchors found, body starts at physical page {body_start}, {len(figures)} figures).")

    # PASS 2: Re-render with exact verified TOC & LOF page numbers
    html2, _ = build_html(chapters, display_map)
    HTML_PATH.write_text(html2, encoding="utf-8")
    pass2_pdf = Path("/tmp/s3hive_book_pass2.pdf")
    print("Pass 2: Re-rendering PDF with exact verified page numbers...")
    chrome_print_pdf(HTML_PATH, pass2_pdf)
    raw_pages2, display_map2, body_start2, total2 = scan_anchors(pass2_pdf)

    # If TOC length shifted by 1 page between Pass 1 and Pass 2, run quick Pass 3 to lock 100% accuracy
    if raw_pages2.get("part-1") != raw_pages.get("part-1"):
        print("  TOC shifted pagination slightly; running Pass 3 to lock exact page numbers...")
        html3, _ = build_html(chapters, display_map2)
        HTML_PATH.write_text(html3, encoding="utf-8")
        chrome_print_pdf(HTML_PATH, pass2_pdf)
        raw_pages2, display_map2, body_start2, total2 = scan_anchors(pass2_pdf)

    print("Stamping running headers, page numbers & clickable PDF outline...")
    final_pages = stamp_headers_and_bookmarks(pass2_pdf, OUT_PDF, chapters, raw_pages2, body_start2)
    size_mb = OUT_PDF.stat().st_size / (1024 * 1024)
    print(f"\nSUCCESS: {OUT_PDF}")
    print(f"  Total Pages : {final_pages}")
    print(f"  File Size   : {size_mb:.2f} MB")
    print(f"  Figures     : {len(figures)}")


if __name__ == "__main__":
    main()
