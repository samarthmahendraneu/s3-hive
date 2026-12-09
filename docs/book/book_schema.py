"""
Shared content schema for the technical reference:
"S3-Hive Technical Reference (AI-Assisted Draft)"

Each chapter module exports a function returning a list of Chapter dicts:
  {
    "part": 1,
    "part_title": "Foundations of a Living Storage Organism",
    "part_subtitle": "...",
    "part_plate": "assets/plate_hardware_swarm.jpg",   # optional, only on first chapter of a part
    "number": 1,                                       # int for chapters, str ("A".."D") for appendices
    "title": "Why a Beehive Has No Boss",
    "epigraph": ("Quote text...", "Attribution"),
    "summary": "2-3 sentence chapter overview.",
    "blocks": [
        ("h2", "Section Title"),
        ("h3", "Subsection Title"),
        ("p", "Rich paragraph with inline `code`, **bold**, and *italic* supported."),
        ("callout", "analogy"|"clever"|"warning"|"note", "Callout Title", "Body text (paragraphs separated by \\n\\n)."),
        ("code", "rust"|"bash"|"http"|"json"|"text", "Listing 1-1: Caption", "verbatim code..."),
        ("equation", "HTML/Unicode display math expression", "Optional caption / variable legend"),
        ("table", "Table 1-1: Caption", ["Col1", "Col2", ...], [["r1c1", "r1c2", ...], ...]),
        ("list", ["**Item 1**: description", "**Item 2**: description"]),
        ("figure", "relative/path/to/svg_or_jpg_or_png", "Figure 1-1: Caption", "wide"|"tall"|"plate"),
    ]
  }
"""

def h2(title: str):
    return ("h2", title)

def h3(title: str):
    return ("h3", title)

def p(text: str):
    return ("p", text)

def analogy(title: str, body: str):
    return ("callout", "analogy", title, body)

def clever(title: str, body: str):
    return ("callout", "clever", title, body)

def warning(title: str, body: str):
    return ("callout", "warning", title, body)

def note(title: str, body: str):
    return ("callout", "note", title, body)

def code(lang: str, caption: str, src: str):
    return ("code", lang, caption, src.strip("\n"))

def eq(formula_html: str, legend: str = ""):
    return ("equation", formula_html, legend)

def table(caption: str, headers: list, rows: list):
    return ("table", caption, headers, rows)

def bullets(items: list):
    return ("list", items)

def fig(path: str, caption: str, style: str = "wide"):
    return ("figure", path, caption, style)
