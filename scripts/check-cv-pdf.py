"""Print a multi-page CV with browser headers enabled; requires Chrome and pypdf.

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
css = (root / "src/CvPreview.css").read_text(encoding="utf-8")
entries = [f"Experience entry {index}: Built accessible interfaces." for index in range(100)]
content = "<h1>CV regression candidate</h1>" + "".join(f"<p>{entry}</p>" for entry in entries)
with tempfile.TemporaryDirectory(prefix="jobfinder-print-") as directory:
    directory = Path(directory)
    source = directory / "cv.html"
    pdf = directory / "cv.pdf"
    source.write_text(
        f'<!doctype html><html><head><title>UNWANTED_BROWSER_TITLE</title><style>{css}</style></head>'
        '<body><main>UNWANTED_APP_UI</main><div class="cv-print-sheet"><div class="cv-paper">'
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
    assert len(pages) > 1, "The fixture must exercise page breaks"
    text = "\n".join(page.extract_text() for page in pages)
    assert "UNWANTED_BROWSER_TITLE" not in text, "Browser title leaked into PDF"
    assert "UNWANTED_APP_UI" not in text, "Application UI leaked into PDF"
    assert "file:///" not in text, "Browser URL leaked into PDF"
    expected = "CV regression candidate " + " ".join(entries)
    assert text.split() == expected.split(), "PDF contains missing content or extra text (date/page numbers)"
    for page in pages:
        assert abs(float(page.mediabox.width) - 595.28) < 1, "Expected A4 width"
        assert abs(float(page.mediabox.height) - 841.89) < 1, "Expected A4 height"
    print(f"PASS: {len(pages)} pages contain the CV without browser headers/footers or app UI")
