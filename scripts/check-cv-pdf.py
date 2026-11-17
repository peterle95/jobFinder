"""Print a CV and cover letter with browser headers enabled; requires Chrome and pypdf.

Run: python scripts/check-cv-pdf.py --browser "path/to/chrome"
"""

import argparse
from html import escape
from pathlib import Path
import subprocess
import tempfile

from pypdf import PdfReader


# LETTER_CHARACTER_BUDGET in src-tauri/src/documents.rs.
LETTER_CHARACTER_BUDGET = 2_200


def budget_letter():
    """The longest built-in cover letter: the company-match form, which has the
    most paragraphs, with three long CV lines that fill the character budget
    exactly. Mirrors render_letter in src-tauri/src/documents.rs."""
    company = "Northwind Payment Infrastructure Engineering and Regional Operations Services GmbH"
    role = "Senior Embedded Software Engineer for Payment Terminal Firmware and Secure Device Platforms"
    focus = ("builds secure payment terminals, card readers and the embedded firmware that runs on them "
             "for retailers, hospitals and public transport operators across Europe and Asia")
    def paragraphs(cv_lines):
        return [
            "Dear Hiring Team,",
            # The tail is TECHNOLOGY_CLAIM in documents.rs; three long Matched Technologies.
            f"I am applying for the {role} position at {company}. "
            "Your focus on Spring Boot, GitHub Actions and Elasticsearch matches my experience.",
            f"{company} {focus}. That is close to work I have already done:",
            f"- {cv_lines[0]}",
            "The requirements in the posting also match my experience:",
            "\n".join(f"- {line}" for line in cv_lines[1:]),
            f"I would welcome the chance to discuss how I can contribute at {company}.",
            "Thank you for considering my application.",
            "Kind regards,\nAlexandra Konstantinopoulou-Whitfield",
        ]
    words = ("Designed implemented and maintained secure firmware update pipelines for embedded payment "
             "terminals with signed images rollback protection hardware security modules field diagnostics "
             "and automated regression testing across several hardware generations and certification audits").split()
    def cv_line(index, length):
        text = f"Line {index + 1}:"
        position = 0
        while len(text) < length:
            text += " " + words[position % len(words)]
            position += 1
        return text[:length].rstrip() + "."
    fixed = sum(map(len, paragraphs(["", "", ""]))) + len("\n\n") * 8 + len("\n")
    remaining = LETTER_CHARACTER_BUDGET - fixed
    lengths = [remaining // 3] * 3
    lengths[0] += remaining - sum(lengths)
    lines = [cv_line(index, length - 1) for index, length in enumerate(lengths)]
    # rstrip may have shortened a line: pad the last word of the first line back to the budget.
    letter = "\n\n".join(paragraphs(lines)) + "\n"
    lines[0] = lines[0][:-1] + "x" * (LETTER_CHARACTER_BUDGET - len(letter)) + "."
    blocks = paragraphs(lines)
    letter = "\n\n".join(blocks) + "\n"
    assert len(letter) == LETTER_CHARACTER_BUDGET, len(letter)
    html = ""
    for block in blocks:
        if block.startswith("- "):
            html += "<ul>" + "".join(f"<li>{escape(item[2:])}</li>" for item in block.split("\n")) + "</ul>"
        else:
            html += "<p>" + "<br>".join(escape(line) for line in block.split("\n")) + "</p>"
    expected = " ".join(word for word in letter.split() if word != "-")
    return html, expected


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser", required=True)
args = parser.parse_args()
root = Path(__file__).resolve().parents[1]
css = (root / "src/DocumentPreview.css").read_text(encoding="utf-8")
cv_entries = [f"Experience entry {index}: Built accessible interfaces." for index in range(100)]
cv_heading = "CV regression candidate"
fixtures = [
    ("CV", f"<h1>{cv_heading}</h1>" + "".join(f"<p>{entry}</p>" for entry in cv_entries),
     cv_heading + " " + " ".join(cv_entries)),
    ("cover letter", *budget_letter()),
]
with tempfile.TemporaryDirectory(prefix="jobfinder-print-") as directory:
    directory = Path(directory)
    for label, content, expected in fixtures:
        source = directory / f"{label}.html"
        pdf = directory / f"{label}.pdf"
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
            assert len(pages) == 1, "A cover letter at the character budget must fit on one page"
        text = "\n".join(page.extract_text() for page in pages)
        assert "UNWANTED_BROWSER_TITLE" not in text, "Browser title leaked into PDF"
        assert "UNWANTED_APP_UI" not in text, "Application UI leaked into PDF"
        assert "UNWANTED_OTHER_DOCUMENT" not in text, "Another document leaked into PDF"
        assert "file:///" not in text, "Browser URL leaked into PDF"
        assert text.split() == expected.split(), "PDF contains missing content or extra text (date/page numbers)"
        for page in pages:
            assert abs(float(page.mediabox.width) - 595.28) < 1, "Expected A4 width"
            assert abs(float(page.mediabox.height) - 841.89) < 1, "Expected A4 height"
        print(f"PASS: {len(pages)} pages contain only the {label} without browser headers/footers or app UI")
