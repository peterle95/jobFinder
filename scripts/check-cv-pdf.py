"""Print a CV and cover letter with browser headers enabled; requires Chrome and pypdf.

Run: python scripts/check-cv-pdf.py --browser "path/to/chrome"
"""

import argparse
from html import escape
from pathlib import Path
import subprocess
import tempfile

from pypdf import PdfReader


# BODY_WORD_LIMIT in src-tauri/src/documents/letter.rs.
BODY_WORD_LIMIT = 400


def budget_letter():
    """UK-style letter at the body-word target, with four evidence paragraphs."""
    name = "Alexandra Konstantinopoulou-Whitfield"
    company = "Northwind Payment Systems"
    role = "Senior Software Engineer"
    header = [name, "21 November 2026", company, f"Application for {role}", "Dear Hiring Manager,"]
    opening = (
        f"I am applying for the {role} position at {company}. "
        f"{company} builds secure payment terminals for public transport operators. "
        "I currently work as Software Engineer at Alder Systems. "
        "I completed an MSc in Software Engineering at Fir University. "
        "Your focus on Spring Boot, GitHub Actions and Elasticsearch matches my experience."
    )
    leads = [
        "My strongest match is in deployment.",
        "My experience also fits testing.",
        "A third match is maintenance.",
        "Finally, my experience fits documentation.",
    ]
    leads = [f"{lead} As Software Engineer at Alder Systems (2022 – present), I" for lead in leads]
    profile = (
        "Embedded software engineer with a background in payment systems. "
        "I like work that lets me talk to the people who use a tool and fix the things that slow them down.\n"
        f"I would like to bring this experience to {company}."
    )
    closing = ("I would welcome the opportunity to discuss my application in an interview. "
               "Thank you for considering my application.")
    footer = ["Yours faithfully", name, "Enclosure: CV"]

    def count(blocks):
        return sum(any(char.isalnum() for char in word) for block in blocks for word in block.split())

    quotes = [
        "ran each new build on a set of readers in the lab so the team could check the steps before a rollout, "
        "set up a way to roll back to the last build if a device lost power, "
        "and wrote a short guide so the staff at each site could check the build and tell us why a unit had stopped",
        "made a set of test cards to check what a reader did when a card was put in or taken out too soon, "
        "kept a log of faults with the task that led to each one, "
        "and made the tests run at night so the team could start each day with a list of faults to check",
        "fixed a bug that made the card reader reboot when a shop lost its link to the bank, "
        "added checks to flag units that sent the same data more than once, "
        "and kept a spare set of each type of reader so we could run tests on the build in use at each site",
        "wrote a guide for staff who had to set up new readers at busy sites with no tech team on hand, "
        "added a way to see which build was on each unit without a trip to the site, "
        "and led a short call with the help desk so they could use the guide on their own",
    ]
    evidence = [f"{lead} {quote}." for lead, quote in zip(leads, quotes)]
    body = [opening, *evidence, profile, closing]
    assert count(body) == BODY_WORD_LIMIT, count(body)
    blocks = [*header, *body, *footer]
    html = "".join(
        f"<p><strong>{escape(block)}</strong></p>" if index == 3 else f"<p>{escape(block)}</p>"
        for index, block in enumerate(blocks)
    )
    return html, " ".join(blocks)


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
            assert len(pages) == 1, "The UK-style cover letter with a 400-word body must fit on one page"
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
