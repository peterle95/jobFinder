# DIN 5008 cover letter (Bewerbungsanschreiben) and the English equivalent

Research note for issue #80. Researched 2026-11-21.

Context: jobFinder's built-in no-LLM generator composes cover letters as Markdown from fixed templates. German letters should follow DIN 5008 form, English letters should get a matching date and subject line, and the target is one A4 page. This note records what the sources actually require so the templates can be checked against them.

## Sources and how much weight they carry

The text of DIN 5008 is paywalled, so no clause below is quoted from the standard itself. The rules are triangulated from the publisher, from official bodies that restate the standard's rule numbers, and from the official German spelling rules.

| Ref | Source | What it is |
| --- | --- | --- |
| [DIN] | DIN Media, "DIN 5008" topic page, https://www.dinmedia.de/de/themenseiten/din-5008 | The standard's publisher |
| [DIN-rev] | DIN, project 04301256 "Schreib- und Gestaltungsregeln...", https://www.din.de/en/getting-involved/standards-committees/nia/projects/wdc-proj:din21:397149073 | Official revision project record |
| [WP] | Wikipedia, "DIN 5008", https://de.wikipedia.org/wiki/DIN_5008 | Secondary; used only where it cites specific 2020 clauses |
| [BayAGO] | Allgemeine Geschäftsordnung für die Behörden des Freistaates Bayern, Anlage 2, https://www.gesetze-bayern.de/Content/Pdf/BayAGO-ANL_2?all=False | Bavarian administrative regulation that adopts DIN 5008 rule by rule |
| [RfdR] | Rat für deutsche Rechtschreibung, "Amtliches Regelwerk" 2024, https://www.rechtschreibrat.com/DOX/RfdR_Amtliches-Regelwerk_2024.pdf | The official German orthography rules |
| [BA-M] | Bundesagentur für Arbeit, Merkblatt "Praktische Bewerbungstipps", https://www.arbeitsagentur.de/vor-ort/datei/merkblatt-praktische-bewerbungstipps_ba096387.pdf | Federal employment agency; contains "Allgemeine Hinweise nach DIN 5008" |
| [BA-K] | Bundesagentur für Arbeit, "Bewerbungskompass Arbeitsstelle" (Oct 2024), https://www.arbeitsagentur.de/vor-ort/datei/bewerbungskompass-arbeitsstelle_ba272278.pdf | Federal employment agency guide |
| [BA-W] | Bundesagentur für Arbeit, "Anschreiben", https://www.arbeitsagentur.de/bildung/bewerbung/anschreiben | Federal employment agency web page |
| [Duden-GK] | Duden Ratgeber Geschäftskorrespondenz, 3rd ed. 2021, Leseprobe: https://shop.duden.de/media/0e/40/6b/1687344249/Leseprobe_9783411742134_Duden_Ratgeber_–_Geschäftskorrespondenz.pdf | Duden guide with "Briefe nach DIN 5008" and "E-Mails – Aufbau nach DIN 5008" |
| [Passau] | Universität Passau, DIN 5008 summary sheet, https://www.uni-passau.de/fileadmin/dokumente/beschaeftigte/kommunikation_marketing/webredaktion/DIN_5008.pdf | University style sheet |
| [OWL] | Purdue OWL, "Basic Business Letters", https://owl.purdue.edu/owl/subject_specific_writing/professional_technical_writing/basic_business_letters/index.html | US reference for business-letter format |
| [Harvard] | Harvard Griffin GSAS, "CVs and Cover Letters" (2025), https://cdn-careerservices.fas.harvard.edu/wp-content/uploads/sites/161/2025/08/gsas-cvs-and-cover-letters-2025.pdf | US university careers office |
| [NCS] | National Careers Service (UK government), "Covering letter", https://nationalcareers.service.gov.uk/careers-advice/covering-letter | UK government careers service |
| [Prospects] | Prospects, "Cover letters" (May 2025), https://prospects.ac.uk/careers-advice/cvs-and-cover-letters/cover-letters | UK graduate careers body (Jisc) |
| [Reading] | University of Reading, "Cover letters", https://www.reading.ac.uk/essentials/Careers/Applications-and-interviews/Applications/Cover-Letters | UK university careers office |
| [GOV.UK] | GOV.UK A to Z style guide, https://guidance.publishing.service.gov.uk/writing-to-gov-uk-standards/style-guides/a-to-z-style-guide/ | UK government date style |

## 1. Status of DIN 5008

- The current edition is DIN 5008:2020-03, "Schreib- und Gestaltungsregeln für die Text- und Informationsverarbeitung". A correction (Berichtigung 1:2020-07) followed. [DIN]
- DIN Media says DIN 5008 is "keine Vorschrift, sondern eine Empfehlung", and that for applications it is "in der Regel nicht verpflichtend". [DIN]
- A revision project was opened on 2025-11-21 and still names 2020-03 as the current edition. No draft or publication date is listed yet. [DIN-rev] The rules below therefore reflect the 2020 edition.
- Where the standard and the official spelling rules differ, the spelling rules win. BayAGO says so explicitly: "Das amtliche Regelwerk zur deutschen Rechtschreibung geht im Zweifelsfall den Bestimmungen der DIN 5008 vor." [BayAGO]

## 2. German letter: blocks and order

The BA Merkblatt maps an application letter onto DIN 5008 line positions on A4. [BA-M]

| Block | Position (BA-M line plan) | Content and rules |
| --- | --- | --- |
| Absender (sender) | Line 1, top left; lines 2–5 below | First and last name, then street, postcode and town, phone, and e-mail. [BA-M] |
| Ort, Datum (place and date) | Line 1, top right | For example "Altötting, 07.06.2016". [BA-M] The BA web page also puts the date top right, right-aligned. [BA-W] |
| Empfänger (recipient) | Lines 9/10: postal note (left empty for ordinary mail). Line 11: company name, complete and exactly as in the posting. Line 12: contact name ("Herr Müller"). Line 13: street or PO box. Line 14: postcode and town. | No blank lines inside the address field. [WP] "z. Hd." or "zu Händen" is no longer written. [BA-M] |
| Betreff (subject) | Line 20/21 | Starts at the left margin line, is not underlined, has no closing full stop, and may be bold. The word "Betreff" itself is no longer written. Two blank lines follow it. [WP] |
| Anrede (salutation) | Line 23 | Starts at the left margin line. One blank line separates it from the text (DIN 5008:2020, 20.9.4, quoted in [WP]). [BA-M] |
| Text (body) | From line 25 | One blank line between paragraphs. The first word after the salutation is lower case unless it is a noun. [BA-M] |
| Grußformel (closing) | One blank line after the text | "Mit freundlichen Grüßen". [BA-M] [WP] [BayAGO, Nr. 12.11] |
| Unterschrift (signature) | Between the closing and the Anlagen | Handwritten signature, then first and last name typed. [BA-M] [BA-K] |
| Anlagen (enclosures) | Four blank lines below the closing, which leaves room for the signature [BA-M]. Alternatively one blank line below the typed name, or to the right of the closing at 125 mm. [WP] [BayAGO, Nr. 12.13.1] | No colon, no underline, may be bold. [BA-M] |

The BA web page gives the same order in its own terms: contact details, date and place, subject, salutation, opening, self-introduction, link to the employer, request for a reply, closing and signature. [BA-W]

Page format: margins of left 2.41 cm, right 2.04 cm, and top and bottom 1.69 cm, font size 12, and "Gesamtumfang möglichst nur eine Seite". [BA-M] The Kompass says "schreiben Sie maximal eine Seite". [BA-K] DIN 5008 also defines Form A and Form B, which differ in how much room the letterhead gets. [WP] Neither form matters for Markdown output, because Markdown has no absolute line positions.

## 3. Standard German phrases

- **Betreff**: "Bewerbung als <Stellenbezeichnung>", optionally followed by the reference.
  - BA example: "Bewerbung als Kauffrau im Einzelhandel / Ihre Anzeige in der XY-Zeitung vom 01.01.2019, Referenznummer: 123456". [BA-K]
  - The BA web page says to use the job title from the posting and add the reference number if one is given. [BA-W]
- **Anrede, no contact known**: "Sehr geehrte Damen und Herren,". [BA-M] [BA-K] The BA calls it acceptable but impersonal and recommends finding out a name. [BA-K] [BA-W]
- **Anrede, contact known**: "Sehr geehrter Herr Müller," or "Sehr geehrte Frau Dr. Schmidt,". The academic title stays and the first name is left out. [BA-M] [BA-W]
- **Opening line**: the BA advises against the stock "Hiermit bewerbe ich mich …" and offers "Mit großem Interesse bewerbe ich mich …" as an alternative. [BA-M]
- **Grußformel**: "Mit freundlichen Grüßen". [BA-M] [BA-W] [RfdR] The Kompass calls "Freundliche Grüße" the more modern form and allows variants such as "Beste Grüße". [BA-K]
- **Anlagen**: the word "Anlagen" (or "Anlage") alone. Listing the individual documents is "überflüssig". [BA-K] [BA-M]

### Punctuation (official spelling rules)

The Amtliches Regelwerk 2024 (§ 72, Hinweis) says the punctuation of salutations and closings rests on convention and names the usual formats. [RfdR]

- "Grußformel: Die Grußformel am Ende bleibt meist ohne Satzzeichen." The example is "Mit freundlichen Grüßen", with no comma, followed by the name.
- Anrede: "Sehr geehrte Damen und Herren, hiermit …". The comma follows the salutation, and the next line starts in lower case.
- Rarely an exclamation mark, followed by an upper-case word: "Lieber Klaus! Ich freue mich …".
- If there is no punctuation after the salutation, as is usual in Switzerland, the next word is upper case (§ 54 E2). The Regelwerk's letter example (§ 54(3)) uses "Sehr geehrte Frau Schröder," / "Mit freundlichen Grüßen" / "Werner Meier".

The BA Merkblatt's e-mail examples write "Mit freundlichen Grüßen," with a comma. That contradicts the Regelwerk, so the generator should not copy it. [BA-M] [RfdR]

## 4. Date formats

- **DIN 5008 prefers numeric ISO 8601, `YYYY-MM-DD`** (for example 2026-11-21).
  - It has been the norm since 1996.
  - `TT.MM.JJJJ` was allowed again in 2001 "sofern keine Missverständnisse entstehen".
  - The 2020 edition allows it for domestic recipients. [WP] (citing DIN 5008:2020, 11.4)
  - BayAGO confirms the preference indirectly: it carves out an exception that the date "kann ... weiterhin in der bisherigen Form (in der Reihenfolge Tag – Monat – Jahr durch Punkte gegliedert)" be written (Nr. 8.4.1). [BayAGO]
- **Alphanumeric form**: "7. Juni 2006", or abbreviated "3. Aug. 2018". [WP] [Passau]
- DIN Media's own examples are "16.06.2024" and "16. Juni 2024". [DIN]
- **What the BA uses**: the BA accepts all three, for example "Altötting, 07. Juni 2016 oder Altötting, 07.06.2016 oder Altötting, 2016-06-07". [BA-M] The BA web page asks for `TT.MM.JJJJ`. [BA-W]
- **Place before the date**: "Ort, Datum" in one line. [BA-M]
- **Weekday**: the official spelling rules show "Donnerstag, 16. Februar 2023" as a valid date line. [RfdR]

**Recommendation for German letters**: "Berlin, 21. November 2026" or "Berlin, 21.11.2026". Both are DIN-conformant for domestic recipients and both are what applicants and recruiters actually see. ISO `2026-11-21` is the most DIN-pure form but reads as technical in a cover letter. Whichever form is chosen, use it everywhere, including dates in the Betreff.

## 5. Named contact: German vs English

| Situation | German | English (US) | English (UK) |
| --- | --- | --- | --- |
| Named man | Sehr geehrter Herr Müller, | Dear Mr. Miller: | Dear Mr Miller |
| Named woman | Sehr geehrte Frau Schmidt, | Dear Ms. Smith: | Dear Ms Smith |
| Doctor | Sehr geehrte Frau Dr. Schmidt, | Dear Dr. Smith: | Dear Dr Smith |
| Unknown | Sehr geehrte Damen und Herren, | Dear Hiring Manager: / "Dear Members of the Search Committee:" | Dear Sir or Madam / Dear Hiring Manager |
| Closing, named | Mit freundlichen Grüßen | Sincerely, | Yours sincerely |
| Closing, unknown | Mit freundlichen Grüßen | Sincerely, | Yours faithfully |

Sources for the table:

- **German**: [BA-M] [BA-K] [BA-W]
- **US**:
  - Salutation is personal title and last name followed by a colon. "Use a colon (:) after the salutation (never a comma) and a comma (,) after the closing." [OWL]
  - The colon form and the unnamed form come from Harvard's template: "Dear Professor/Dr. Last Name:", or if the name is unknown, "Dear Members of the Search Committee:". The closing is "Sincerely,". [Harvard]
- **UK**:
  - A named contact takes "Yours sincerely". "Dear Sir or Madam", "Dear Hiring manager" and similar take "Yours faithfully". [NCS] [Prospects] [Reading]
  - The examples are "Dear Ms Smith" and others without a full stop after the title. [Reading]

The German closing does not change with whether a name is known. The English UK closing does. With no named contact, the German salutation is gender-neutral by construction. The English "Dear Mr./Ms." form needs a known gender. When the gender is not known, the safe choices are the full name ("Dear Alex Smith") or the unnamed form. This is an inference, and none of the sources above states it as a rule.

## 6. E-mail and portal applications: what is dropped

- **German e-mail**:
  - The cover letter either goes in the e-mail body or is attached as a PDF. [BA-M]
  - When it is attached, the e-mail itself stays short, refers to the attachments, and puts full contact details after the closing. [BA-K]
  - The e-mail subject should be meaningful, for example "Bewerbung als Verkäuferin - Ihre Stellenanzeige Nr. xx". [BA-M] [BA-K]
  - Duden's DIN 5008 e-mail structure has no postal address block and no date line. It runs: header fields (An/Cc/Bcc/Betreff), optional reference, Anrede, text with blank lines between paragraphs, Grußformel, name, and contact details (signature block). [Duden-GK]
- **Signature**:
  - Post: handwritten. E-mail: a scanned image. [BA-W]
  - Typed, or scanned in blue. [BA-M]
  - Online forms with free-text fields: a signature is "in der Regel weder möglich noch nötig". [BA-W]
- **Portals**:
  - Upload individual PDFs. [BA-K]
  - Some companies no longer ask for a cover letter in online applications at all. [BA-W]
- **English e-mail**:
  - "In an e-mail message, you would omit both your and the addressee's contact information, as well as the date. Simply start with the salutation. If you include the cover letter as an attachment, use proper letter format." [Harvard]
  - Street addresses "are not typically included, since most communication is purely electronic". [Harvard]
  - UK guides allow either the letter in the e-mail body or a PDF attached to a brief e-mail. [Prospects] [Reading]

What this means for a Markdown letter:

- **Attached PDF**: keep the full letter form. Use the sender block, recipient block, date, subject, salutation, body, closing, name, and Anlagen.
- **Pasted into an e-mail or portal text field**: drop the recipient address and the date. The Betreff becomes the e-mail subject. Drop the "Anlagen" line, because attachments are visible anyway. Keep the salutation, body, closing, and typed name, and add contact details under the name.

## 7. English cover-letter conventions

- **US block format**:
  - Order: sender address (the name goes at the bottom, not here), date, inside address, salutation, body, closing, four lines for the signature, typed name, then "Enclosures".
  - Everything is left-justified and single-spaced, with a blank line between paragraphs. [OWL]
  - Date written out as "June 11, 2001". [OWL]
  - Harvard's 2025 template uses "Month Day, Year" under the sender block and before the contact's name, title, institution and address. It ends "Sincerely," / optional scanned signature / typed name / phone and e-mail. [Harvard]
- **UK**:
  - The sender's address goes top right. The recipient's name and address go below on the left, followed by the date and any job reference. [Reading]
  - GOV.UK writes dates as "4 June 2017": no ordinal and no comma. [GOV.UK]
  - Length is one side of A4 [Reading], and the letter "should not exceed one A4 page". [Prospects]
  - Usually 3–5 paragraphs. Name the job and the "reference number if there is one". [NCS]
- **Subject line**:
  - US business-letter guidance does not include a subject line in the standard block. [OWL] [Harvard]
  - UK guides put the job reference under the date [Reading] or name it in the opening paragraph [NCS].
  - A bold "Application for <Job title>" line between the date and the salutation is therefore acceptable in English, but it is optional. Unlike the German Betreff, no source requires it. The word "Re:" is not needed.

**Recommendation for English letters, to match the German layout**: use the UK date format "21 November 2026". It is unambiguous for a reader in Germany and needs no comma rule. Add a bold subject line "Application for <Job title> (Ref. <id>)" in the Betreff position. Use "Dear Ms Smith," with "Yours sincerely" when a contact is named, and "Dear Hiring Manager," with "Yours faithfully" otherwise. These are the UK pairs, with a comma after the salutation, which UK open-style letters commonly use. If the templates target US readers instead, switch to "November 21, 2026", "Dear Ms. Smith:" and "Sincerely,". Do not mix the two styles in one letter.

## 8. Recommended Markdown templates (one A4 page)

Markdown cannot express DIN line positions, right alignment or the 125 mm tab. The templates keep the block order and the blank-line rules, and use a trailing backslash for line breaks inside a block. A body of three or four short paragraphs, about 250–350 words, fits one A4 page at 12 pt with the BA margins. This is an estimate, not a sourced figure.

German, postal or PDF form:

```markdown
Vorname Nachname\
Straße Nr.\
PLZ Ort\
Telefon · E-Mail

Firma GmbH\
Frau Dr. Erika Schmidt\
Straße Nr.\
PLZ Ort

Berlin, 21. November 2026

**Bewerbung als Softwareentwicklerin – Kennziffer 4711**

Sehr geehrte Frau Dr. Schmidt,

mit großem Interesse habe ich Ihre Stellenanzeige gelesen …

…

Mit freundlichen Grüßen

Vorname Nachname

Anlagen
```

With no contact known, drop the contact line from the address and use "Sehr geehrte Damen und Herren,". The date may move above the recipient block, top right, as the BA line plan does [BA-M]. In Markdown, putting it directly before the Betreff, as DIN 5008's information block does, avoids the need for right alignment.

English, matching form:

```markdown
First Last\
Street No.\
Postcode Town\
Phone · E-mail

Company Ltd\
Ms Jane Smith\
Street No.\
Postcode Town

21 November 2026

**Application for Software Developer (Ref. 4711)**

Dear Ms Smith,

I am writing to apply for …

…

Yours sincerely

First Last

Enclosures: CV, references
```

E-mail or portal variant, for either language: drop the recipient block, the date and the Anlagen line. The bold subject line becomes the e-mail subject. Add phone and e-mail under the typed name. [BA-K] [Harvard] [Duden-GK]

## 9. Conflicts and open points

1. **Date format.** DIN 5008 prefers `YYYY-MM-DD` [WP] [BayAGO]. The BA web page uses `TT.MM.JJJJ` [BA-W], and the alphanumeric form is equally valid [DIN] [Passau]. Pick one and make it a single setting.
2. **Comma after the closing.** The BA Merkblatt's e-mail examples have "Mit freundlichen Grüßen," [BA-M]. The official spelling rules show it without punctuation [RfdR]. Follow [RfdR].
3. **Listing enclosures.** The BA says listing them is unnecessary [BA-K] [BA-M]. Many templates still list them. "Anlagen" alone is the safe default for German. The English "Enclosures" can stay bare too [OWL].
4. **"Mit freundlichen Grüßen" vs "Freundliche Grüße".** Both are fine. The BA calls the second more modern [BA-K]. The standard and the Regelwerk examples use the first.
5. **Gendered salutations.** The generator needs the contact's form of address (Herr/Frau, Mr/Ms) as data. It cannot guess it from the name. A gender-neutral fallback such as "Guten Tag Alex Schmidt," is used in practice, but none of the sources above covers it.
6. **Position of the date in Markdown.** DIN places it top right in line 1 (BA plan) or in the information block to the right of the address [WP]. Plain Markdown cannot do either. Putting it on its own line before the Betreff keeps the reading order.
7. **DIN 5008 revision.** A new edition is in progress since 2025-11-21 [DIN-rev]. Re-check the date and Betreff rules when it is published.
