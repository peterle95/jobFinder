"""Print a CV and cover letter with browser headers enabled; requires Chrome and pypdf.

Run: python scripts/check-cv-pdf.py --browser "path/to/chrome"
"""

import argparse
from pathlib import Path
import subprocess
import tempfile

from pypdf import PdfReader


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser", required=True)
args = parser.parse_args()
root = Path(__file__).resolve().parents[1]
css = (root / "src/DocumentPreview.css").read_text(encoding="utf-8")
fixtures = [
    ("CV", [f"Experience entry {index}: Built accessible interfaces." for index in range(100)]),
    ("cover letter", ["Dear hiring team,", "I build accessible interfaces.", "Kind regards, Alex"]),
]
with tempfile.TemporaryDirectory(prefix="jobfinder-print-") as directory:
    directory = Path(directory)
    for label, entries in fixtures:
        source = directory / f"{label}.html"
        pdf = directory / f"{label}.pdf"
        heading = f"{label} regression candidate"
        content = f"<h1>{heading}</h1>" + "".join(f"<p>{entry}</p>" for entry in entries)
        source.write_text(
            f'<!doctype html><html><head><title>UNWANTED_BROWSER_TITLE</title><style>{css}</style></head>'
            '<body><main>UNWANTED_APP_UI<div class="document-preview">UNWANTED_OTHER_DOCUMENT</div></main>'
            '<div class="document-print-sheet"><div class="document-paper">'
            f'{content}</div></div></body></html>',
            encoding="utf-8",
        )
        # Chrome's CLI enables browser headers/footers by default: do not suppress them here.
        subprocess.run(
            [args.browser, "--headless", "--disable-gpu",
             f"--user-data-dir={directory / 'profile'}", f"--print-to-pdf={pdf}", source.as_uri()],
            check=True, capture_output=True, timeout=60,
        )
        pages = PdfReader(pdf).pages
        if label == "CV":
            assert len(pages) > 1, "The CV fixture must exercise page breaks"
        else:
            assert len(pages) == 1, "The short cover letter must fit on one page"
        text = "\n".join(page.extract_text() for page in pages)
        assert "UNWANTED_BROWSER_TITLE" not in text, "Browser title leaked into PDF"
        assert "UNWANTED_APP_UI" not in text, "Application UI leaked into PDF"
        assert "UNWANTED_OTHER_DOCUMENT" not in text, "Another document leaked into PDF"
        assert "file:///" not in text, "Browser URL leaked into PDF"
        expected = heading + " " + " ".join(entries)
        assert text.split() == expected.split(), "PDF contains missing content or extra text (date/page numbers)"
        for page in pages:
            assert abs(float(page.mediabox.width) - 595.28) < 1, "Expected A4 width"
            assert abs(float(page.mediabox.height) - 841.89) < 1, "Expected A4 height"
        print(f"PASS: {len(pages)} pages contain only the {label} without browser headers/footers or app UI")
