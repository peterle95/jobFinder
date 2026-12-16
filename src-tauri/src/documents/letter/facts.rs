//! Facts come only from explicit associations in the CV, plus two bounded
//! best-effort inferences that use the CV's own lines: `entry_recency`
//! ranks Experience entries only to choose which bullets to quote (it
//! claims nothing in the letter), and a closed past Education period can
//! prove a completed degree. Unfamiliar entries are otherwise left alone.
use chrono::Datelike;

use super::{cv_slot, Cv, Entry, Line, SectionKind, Slot};
use crate::documents::Content;

const RANGE: &[&str] = &[" - ", " – ", " — ", "–", "—", " to "];

pub(super) struct Role<'a> {
    pub(super) title: &'a str,
    employer: &'a str,
    heading: &'a str,
}

impl Role<'_> {
    pub(super) fn slots(&self) -> [Slot; 2] {
        [
            cv_slot(self.title, self.heading),
            cv_slot(self.employer, self.heading),
        ]
    }
}

pub(super) fn role(entry: &Entry) -> Option<Role<'_>> {
    let heading = entry.heading.as_ref()?;
    let (title, employer) = association(heading.text()?, &[" - ", " – ", " — ", " at "])?;
    Some(Role {
        title,
        employer,
        heading: heading.markdown(),
    })
}

fn association<'a>(text: &'a str, separators: &[&str]) -> Option<(&'a str, &'a str)> {
    let (left, right) = separators
        .iter()
        .find_map(|separator| text.split_once(separator))?;
    (left.chars().any(char::is_alphabetic)
        && right.chars().any(char::is_alphabetic)
        && !separators
            .iter()
            .any(|separator| left.contains(separator) || right.contains(separator)))
    .then_some((left.trim(), right.trim()))
}

fn metadata(entry: &Entry) -> impl Iterator<Item = &Line> {
    entry.period.iter().chain(
        entry
            .lines
            .iter()
            .take_while(|line| !matches!(line, Line::Bullet(..)))
            .filter(|line| matches!(line, Line::Text(_))),
    )
}

pub(super) fn job_slots(entry: &Entry, german: bool) -> Option<[Slot; 3]> {
    if german && entry.unparsed_german {
        return None;
    }
    let [title, employer] = role(entry)?.slots();
    let mut lines = metadata(entry);
    let period_line = lines.next()?;
    let period = emphasized(period_line.text()?);
    let (start, end) = period_bounds(period, german)?;
    if end.is_some_and(|end| start.is_after(end)) {
        return None;
    }
    if lines.any(|line| {
        line.text()
            .is_some_and(|text| period_bounds(emphasized(text), german).is_some())
    }) {
        return None;
    }
    Some([title, employer, cv_slot(period, period_line.markdown())])
}

fn experience_entries(cv: &Cv) -> impl Iterator<Item = &Entry> {
    cv.sections
        .iter()
        .filter(|s| s.kind == SectionKind::Experience)
        .filter_map(|section| match &section.content {
            Content::Entries { entries, .. } => Some(entries),
            _ => None,
        })
        .flatten()
}

pub(super) fn parsed_role<'a>(entry: &'a Entry, german: bool) -> Option<Role<'a>> {
    if german && entry.unparsed_german {
        None
    } else {
        role(entry)
    }
}

pub(super) fn current_job(cv: &Cv, german: bool) -> Option<(Role<'_>, &str)> {
    let jobs = experience_entries(cv)
        .filter_map(|entry| {
            let mut primary = false;
            let mut current = None;
            let mut ended = false;
            for line in metadata(entry) {
                let text = emphasized(line.text()?);
                primary |= text.eq_ignore_ascii_case(if german {
                    "Haupttätigkeit"
                } else {
                    "primary role"
                });
                if is_current(text, german) {
                    current = Some(line.markdown());
                } else if let Some((_, end)) = period_bounds(text, german) {
                    if end.is_none() {
                        current = Some(line.markdown());
                    } else {
                        ended = true;
                    }
                }
            }
            let role = parsed_role(entry, german);
            Some((primary, role, current?, ended))
        })
        .collect::<Vec<_>>();
    let (_, role, marker, ended) = if jobs.len() == 1 {
        jobs.into_iter().next()?
    } else {
        let mut primary = jobs.into_iter().filter(|(primary, ..)| *primary);
        let only = primary.next()?;
        if primary.next().is_some() {
            return None;
        }
        only
    };
    (!ended).then_some((role?, marker))
}

/// The latest-ended Experience entry, for use when no job is current.
/// A headed entry with no clean closed period (current, open-ended, undated,
/// reversed or multiply dated) could be the latest, so it blocks the
/// sentence. An older entry whose title/company does not parse does not:
/// only the latest-by-end-date entry needs a parsable role.
pub(super) fn most_recent_job(cv: &Cv, german: bool) -> Option<(Role<'_>, &str)> {
    let mut candidates: Vec<(Date, Option<Role<'_>>, &str)> = Vec::new();
    for entry in experience_entries(cv) {
        if entry.heading.is_none() {
            continue;
        }
        let mut period: Option<(Date, Date, &str)> = None;
        for line in metadata(entry) {
            let Some(text) = line.text() else { continue };
            let text = emphasized(text);
            if is_current(text, german) {
                return None;
            }
            if let Some((start, end)) = period_bounds(text, german) {
                let Some(end) = end else { return None };
                if period.is_some() {
                    return None;
                }
                period = Some((start, end, line.markdown()));
            }
        }
        let (start, end, period_line) = period?;
        if !matches!(
            end.ordering(start),
            Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
        ) {
            return None;
        }
        candidates.push((end, parsed_role(entry, german), period_line));
    }
    let winner = (0..candidates.len()).find(|&index| {
        let end = candidates[index].0;
        candidates
            .iter()
            .enumerate()
            .all(|(other_index, (other, ..))| {
                other_index == index || end.ordering(*other) == Some(std::cmp::Ordering::Greater)
            })
    })?;
    let (_, role, period_line) = candidates.into_iter().nth(winner)?;
    Some((role?, period_line))
}

/// Best-effort recency rank used only to choose role-matched bullets: a
/// current or open-ended period outranks any ended one, otherwise the
/// period end orders entries (a year-only end counts as that year's
/// start). Entries without a recognisable period have no rank; the
/// caller then keeps CV order. This makes no claim in the letter: it
/// only picks which Experience entry supplies the quoted bullets.
pub(super) fn entry_recency(entry: &Entry, german: bool) -> Option<(bool, u16, u8)> {
    for line in metadata(entry) {
        let Some(text) = line.text() else { continue };
        let text = emphasized(text);
        if is_current(text, german) {
            return Some((true, u16::MAX, u8::MAX));
        }
        if let Some((_, end)) = period_bounds(text, german) {
            return Some(match end {
                None => (true, u16::MAX, u8::MAX),
                Some(date) => (false, date.year, date.month.unwrap_or(0)),
            });
        }
    }
    None
}

fn emphasized(text: &str) -> &str {
    ["**", "__", "*", "_"]
        .iter()
        .find_map(|mark| text.strip_prefix(mark)?.strip_suffix(mark))
        .unwrap_or(text)
        .trim()
}

fn period_bounds(text: &str, german: bool) -> Option<(Date, Option<Date>)> {
    RANGE.iter().find_map(|separator| {
        let (start, end) = text.split_once(separator)?;
        let start = date(start.trim())?;
        let end = end.trim();
        if is_current(end, german) {
            Some((start, None))
        } else {
            Some((start, Some(date(end)?)))
        }
    })
}

fn is_current(text: &str, german: bool) -> bool {
    let markers: &[&str] = if german {
        &["heute"]
    } else {
        &["present", "current", "now"]
    };
    markers
        .iter()
        .any(|status| text.eq_ignore_ascii_case(status))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Date {
    year: u16,
    month: Option<u8>,
}

impl Date {
    fn is_after(self, other: Self) -> bool {
        // A year-only endpoint provides no basis for ordering months in that year.
        self.ordering(other) == Some(std::cmp::Ordering::Greater)
    }

    fn ordering(self, other: Self) -> Option<std::cmp::Ordering> {
        if self.year != other.year {
            return Some(self.year.cmp(&other.year));
        }
        match (self.month, other.month) {
            (Some(a), Some(b)) => Some(a.cmp(&b)),
            (None, None) => Some(std::cmp::Ordering::Equal),
            _ => None,
        }
    }
}

fn month_number(name: &str) -> Option<u8> {
    if let Ok(month) = name.parse::<chrono::Month>() {
        return Some(month.number_from_month() as u8);
    }
    // German month names, with umlauts folded (März also parses as Maerz).
    let mut folded = String::with_capacity(name.len());
    for character in name.trim_end_matches('.').to_lowercase().chars() {
        match character {
            'ä' => folded.push_str("ae"),
            'ö' => folded.push_str("oe"),
            'ü' => folded.push_str("ue"),
            'ß' => folded.push_str("ss"),
            _ => folded.push(character),
        }
    }
    Some(match folded.as_str() {
        "januar" | "jan" => 1,
        "februar" | "feb" => 2,
        "maerz" | "marz" | "mrz" => 3,
        "april" | "apr" => 4,
        "mai" => 5,
        "juni" | "jun" => 6,
        "juli" | "jul" => 7,
        "august" | "aug" => 8,
        "september" | "sep" | "sept" => 9,
        "oktober" | "okt" => 10,
        "november" | "nov" => 11,
        "dezember" | "dez" => 12,
        _ => return None,
    })
}

fn date(text: &str) -> Option<Date> {
    let year = |value: &str| {
        (value.len() == 4 && value.bytes().all(|b| b.is_ascii_digit()))
            .then(|| value.parse::<u16>().ok())
            .flatten()
    };
    let month = |value: &str| {
        value
            .parse::<u8>()
            .ok()
            .filter(|m| value.len() <= 2 && (1..=12).contains(m))
    };
    let (year, month) = if let Some((m, y)) = text.split_once('/') {
        (year(y)?, Some(month(m)?))
    } else if let Some((y, m)) = text.split_once('-') {
        (year(y)?, Some(month(m)?))
    } else if let Some((name, y)) = text.split_once(' ') {
        (year(y)?, Some(month_number(name)?))
    } else {
        (year(text)?, None)
    };
    Some(Date { year, month })
}

pub(super) struct Degree<'a> {
    name: &'a str,
    institution: &'a str,
    line: &'a str,
    pub(super) status_line: &'a str,
    pub(super) uses_an: bool,
}

impl Degree<'_> {
    pub(super) fn slots(&self) -> [Slot; 2] {
        [
            cv_slot(self.name, self.line),
            cv_slot(self.institution, self.line),
        ]
    }
}

fn normalized_status(text: &str) -> String {
    let lower = text.trim().to_lowercase();
    lower.split('.').next().unwrap_or("").trim().to_owned()
}

fn is_in_progress_status(status: &str, german: bool) -> bool {
    matches!(status, "in progress" | "ongoing" | "not completed")
        || status.starts_with("expected ")
        || (german && matches!(status, "laufend" | "nicht abgeschlossen"))
        || (german && status.starts_with("voraussichtlich "))
}

/// Whole-word scan used only for heading entries: a marker anywhere in the
/// entry's metadata blocks inference, even when it is not the whole status.
fn has_in_progress_marker(text: &str) -> bool {
    let lower = text.to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|character: char| !character.is_alphabetic())
        .filter(|token| !token.is_empty())
        .collect();
    const SINGLE: &[&str] = &[
        "laufend",
        "derzeit",
        "voraussichtlich",
        "expected",
        "ongoing",
        "present",
        "heute",
    ];
    tokens.iter().any(|token| SINGLE.contains(token))
        || tokens.windows(2).any(|pair| {
            (pair[0] == "in" && pair[1] == "progress")
                || (pair[0] == "not" && pair[1] == "completed")
                || (pair[0] == "nicht" && pair[1] == "abgeschlossen")
        })
}

fn has_completion_marker(status: &str, german: bool) -> bool {
    let markers: &[&str] = if german {
        &["abschluss", "abgeschlossen"]
    } else {
        &["completed", "awarded", "graduated"]
    };
    markers.iter().any(|marker| {
        status == *marker
            || status
                .strip_prefix(marker)
                .and_then(|rest| rest.strip_prefix(if german { " " } else { " in " }))
                .and_then(date)
                .is_some()
    })
}

// Accept a comma-delimited statement or a Markdown entry. Comma and plain
// lines keep the explicit-marker rule unchanged: a bare year there (for
// example a status segment of just "2023") is not a completion marker and
// never triggers inference. A heading entry instead scans its following
// metadata lines (the Text lines before the next heading or bullet, as
// `metadata` does for Experience entries), in this order: an explicit
// completion marker wins even when an in-progress marker token appears in
// another metadata line; otherwise in-progress markers block inference;
// otherwise a single closed period whose end is unambiguously before the
// letter date qualifies by inference. "Unambiguously before" uses
// `Date::ordering`, so a year-only end in the letter's own year (ordering
// unknown) does not count. Only proven degrees (explicit marker or
// inference-eligible period, with an institution to name) enter the
// ranking, from heading entries just as from comma lines, so an unproven
// entry never suppresses a proven lower degree.
pub(super) fn highest_completed_degree(
    cv: &Cv,
    german: bool,
    letter_date: chrono::NaiveDate,
) -> Option<Degree<'_>> {
    let letter_date = Date {
        year: u16::try_from(letter_date.year()).unwrap_or_default(),
        month: Some(letter_date.month() as u8),
    };
    let mut candidates = Vec::new();
    for section in cv
        .sections
        .iter()
        .filter(|s| s.kind == SectionKind::Education)
    {
        let Content::Free(lines) = &section.content else {
            continue;
        };
        for (index, line) in lines.iter().enumerate() {
            let Some(text) = line.text() else { continue };
            let text = emphasized(text);
            let mut heading_complete = false;
            let mut heading_explicit = false;
            let mut heading_in_progress = false;
            let mut heading_support = None;
            let (degree, institution, status, status_line) =
                if let Some((degree, rest)) = text.split_once(',') {
                    let (institution, status) = rest.split_once(',').unwrap_or(("", ""));
                    (degree, institution.trim(), status, line.markdown())
                } else if let Line::Heading(..) = line {
                    let (degree, institution) =
                        association(text, &[" - ", " – ", " — ", " at "]).unwrap_or((text, ""));
                    let metadata: Vec<&Line> = lines[index + 1..]
                        .iter()
                        .take_while(|next| !matches!(next, Line::Heading(..) | Line::Bullet(..)))
                        .filter(|next| matches!(next, Line::Text(_)))
                        .collect();
                    // Explicit completion is checked first: it wins even
                    // when a stray in-progress marker token appears in
                    // another metadata line. Markers block only inference.
                    if let Some(detail) = metadata.iter().find(|next| {
                        has_completion_marker(
                            &normalized_status(emphasized(next.text().unwrap_or(""))),
                            german,
                        )
                    }) {
                        heading_complete = true;
                        heading_explicit = true;
                        heading_support = Some(detail.markdown());
                    }
                    heading_in_progress = has_in_progress_marker(text)
                        || metadata.iter().any(|next| {
                            let next_text = emphasized(next.text().unwrap_or(""));
                            has_in_progress_marker(next_text)
                                || is_in_progress_status(&normalized_status(next_text), german)
                        });
                    if !heading_explicit && !heading_in_progress {
                        let mut periods = metadata.iter().filter_map(|next| {
                            let (start, end) =
                                period_bounds(emphasized(next.text().unwrap_or("")), german)?;
                            Some((start, end, next.markdown()))
                        });
                        if let Some((start, Some(end), period_line)) = periods.next() {
                            if periods.next().is_none()
                                && end.ordering(letter_date) == Some(std::cmp::Ordering::Less)
                                && start.ordering(end) != Some(std::cmp::Ordering::Greater)
                            {
                                heading_complete = true;
                                heading_support = Some(period_line);
                            }
                        }
                    }
                    let detail = metadata.first().copied();
                    match detail {
                        Some(detail @ Line::Text(status)) => (
                            degree,
                            institution,
                            emphasized(status.trim()),
                            detail.markdown(),
                        ),
                        _ => (degree, institution, "", line.markdown()),
                    }
                } else {
                    (text, "", "", line.markdown())
                };
            let degree = degree.trim();
            let (rank, uses_an) = match degree.split_whitespace().next()? {
                "Promotion" if german => (3, false),
                "PhD" | "Ph.D." | "Doctorate" => (3, false),
                "MSc" | "M.Sc." | "MA" | "M.A." | "MBA" => (2, true),
                "Master" | "Master's" => (2, false),
                "BSc" | "B.Sc." | "BA" | "B.A." | "BEng" | "Bachelor" | "Bachelor's" => (1, false),
                _ => continue,
            };
            let is_heading = matches!(line, Line::Heading(..)) && !text.contains(',');
            let status = normalized_status(status);
            let explicit =
                heading_explicit || (!is_heading && has_completion_marker(&status, german));
            if !explicit && (heading_in_progress || is_in_progress_status(&status, german)) {
                continue;
            }
            let complete = if is_heading {
                heading_complete
            } else {
                explicit
            };
            // Only proven degrees enter the ranking, so an unproven entry
            // (future or open period, no marker) never suppresses a proven
            // lower degree.
            if complete && institution.chars().any(char::is_alphabetic) {
                candidates.push((
                    rank,
                    Degree {
                        name: degree,
                        institution,
                        line: line.markdown(),
                        status_line: heading_support.unwrap_or(status_line),
                        uses_an,
                    },
                ));
            }
        }
    }
    let highest = candidates.iter().map(|(rank, _)| *rank).max()?;
    let mut highest = candidates.into_iter().filter(|(rank, _)| *rank == highest);
    let (_, first) = highest.next()?;
    highest
        .all(|(_, candidate)| {
            (candidate.name, candidate.institution) == (first.name, first.institution)
        })
        .then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::documents::{parse_cv, DocumentLanguage};

    fn most_recent(text: &str, german: bool) -> Option<(String, String, String)> {
        let cv = parse_cv(
            text,
            if german {
                DocumentLanguage::German
            } else {
                DocumentLanguage::English
            },
        );
        let (role, support) = most_recent_job(&cv, german)?;
        let [title, employer] = role.slots();
        let value = |slot: Slot| match slot {
            Slot::Cv { value, .. } => value,
            _ => panic!("expected a CV slot"),
        };
        Some((value(title), value(employer), support.to_owned()))
    }

    fn en_cv(body: &str) -> String {
        format!("# Alex Example\n\n## Experience\n\n{body}")
    }

    fn completed_degree(
        text: &str,
        german: bool,
        letter_date: chrono::NaiveDate,
    ) -> Option<(String, String, String)> {
        let cv = parse_cv(
            text,
            if german {
                DocumentLanguage::German
            } else {
                DocumentLanguage::English
            },
        );
        let degree = highest_completed_degree(&cv, german, letter_date)?;
        let [name, institution] = degree.slots();
        let value = |slot: Slot| match slot {
            Slot::Cv { value, .. } => value,
            _ => panic!("expected a CV slot"),
        };
        Some((
            value(name),
            value(institution),
            degree.status_line.to_owned(),
        ))
    }

    fn letter_day(year: i32, month: u32, day: u32) -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn english_degree_entry_with_past_period_is_completed() {
        let cv = "# Nora Linden\n\n## Education\n\n\
            ### Bachelor of Science in Economics - Pine University\n\
            Sept. 2014 - Apr. 2020\n";
        assert_eq!(
            completed_degree(cv, false, letter_day(2026, 11, 21)),
            Some((
                "Bachelor of Science in Economics".to_owned(),
                "Pine University".to_owned(),
                "Sept. 2014 - Apr. 2020".to_owned(),
            ))
        );
    }

    #[test]
    fn unproven_higher_degree_does_not_suppress_proven_lower_degree() {
        let letter = letter_day(2026, 11, 21);
        let expected = Some((
            "Bachelor of Science in Economics".to_owned(),
            "Pine University".to_owned(),
            "Sept. 2014 - Apr. 2020".to_owned(),
        ));
        for master_period in ["Sept. 2024 - Apr. 2028", "Sept. 2024 - present"] {
            let cv = format!(
                "# Nora Linden\n\n## Education\n\n\
                 ### Master of Science in Economics - Oak University\n\
                 {master_period}\n\n\
                 ### Bachelor of Science in Economics - Pine University\n\
                 Sept. 2014 - Apr. 2020\n"
            );
            assert_eq!(
                completed_degree(&cv, false, letter),
                expected,
                "{master_period}"
            );
        }
        // When both are proven, the higher degree still wins.
        let cv = "# Nora Linden\n\n## Education\n\n\
            ### Master of Science in Economics - Oak University\n\
            Sept. 2020 - Apr. 2024\n\n\
            ### Bachelor of Science in Economics - Pine University\n\
            Sept. 2014 - Apr. 2020\n";
        assert_eq!(
            completed_degree(cv, false, letter),
            Some((
                "Master of Science in Economics".to_owned(),
                "Oak University".to_owned(),
                "Sept. 2020 - Apr. 2024".to_owned(),
            ))
        );
    }

    #[test]
    fn explicit_completion_beats_stray_in_progress_marker() {
        let letter = letter_day(2026, 11, 21);
        let cv = "# Nora Linden\n\n## Education\n\n\
            ### BSc Computing - Pine College\n\
            **Completed in 2020**\n\
            Present responsibilities include mentoring.\n";
        assert_eq!(
            completed_degree(cv, false, letter),
            Some((
                "BSc Computing".to_owned(),
                "Pine College".to_owned(),
                "**Completed in 2020**".to_owned(),
            ))
        );
        // Inference (no explicit completion) is still blocked by a marker.
        let inferred = "# Nora Linden\n\n## Education\n\n\
            ### BSc Computing - Pine College\n\
            Sept. 2014 - Apr. 2020\n\
            Expected 2020\n";
        assert_eq!(completed_degree(inferred, false, letter), None);
        // German: an explicit completion wins over a stray "derzeit" token.
        let german = "# Nora Linden\n\n## Ausbildung\n\n\
            ### BSc Informatik – Pine College\n\
            **Abgeschlossen 2020**\n\
            Derzeit betreut sie Kunden.\n";
        assert_eq!(
            completed_degree(german, true, letter),
            Some((
                "BSc Informatik".to_owned(),
                "Pine College".to_owned(),
                "**Abgeschlossen 2020**".to_owned(),
            ))
        );
    }

    #[test]
    fn german_degree_entry_with_past_period_is_completed() {
        let cv = "# Nora Linden\n\n## Ausbildung\n\n\
            ### Bachelor in Informatik – Pine College\n\
            Sept. 2014 – Apr. 2020\n";
        assert_eq!(
            completed_degree(cv, true, letter_day(2026, 11, 21)),
            Some((
                "Bachelor in Informatik".to_owned(),
                "Pine College".to_owned(),
                "Sept. 2014 – Apr. 2020".to_owned(),
            ))
        );
    }

    #[test]
    fn english_degree_entry_with_explicit_status_is_completed() {
        let cv = "# Nora Linden\n\n## Education\n\n\
            ### BSc Computing - Pine College\n\
            **Completed in 2020**\n";
        assert_eq!(
            completed_degree(cv, false, letter_day(2026, 11, 21)),
            Some((
                "BSc Computing".to_owned(),
                "Pine College".to_owned(),
                "**Completed in 2020**".to_owned(),
            ))
        );
    }

    #[test]
    fn english_degree_entry_with_past_year_only_period_is_completed() {
        let cv = "# Nora Linden\n\n## Education\n\n\
            ### Bachelor of Science in Economics - Pine University\n\
            2014 - 2020\n";
        assert_eq!(
            completed_degree(cv, false, letter_day(2026, 11, 21)),
            Some((
                "Bachelor of Science in Economics".to_owned(),
                "Pine University".to_owned(),
                "2014 - 2020".to_owned(),
            ))
        );
    }

    #[test]
    fn degree_entry_needs_unambiguous_past_closed_period_without_markers() {
        let letter = letter_day(2026, 11, 21);
        for period in [
            "Sept. 2024 - Apr. 2028",
            "Sept. 2022 - present",
            "2018 - 2026",
        ] {
            let cv = format!(
                "# Nora Linden\n\n## Education\n\n\
                 ### Bachelor of Science in Economics - Pine University\n\
                 {period}\n"
            );
            assert_eq!(completed_degree(&cv, false, letter), None, "{period}");
        }
        let marked = "# Nora Linden\n\n## Education\n\n\
            ### Bachelor of Science in Economics - Pine University\n\
            Sept. 2014 - Apr. 2020\n\
            Expected 2020\n";
        assert_eq!(completed_degree(marked, false, letter), None);
        let german_marked = "# Nora Linden\n\n## Ausbildung\n\n\
            ### Master in Informatik – Oak University\n\
            2020 – 2024\n\
            laufend\n";
        assert_eq!(completed_degree(german_marked, true, letter), None);
        // Comma lines keep the explicit-marker rule: a bare year is not one.
        let bare_year = "# Nora Linden\n\n## Education\n\n\
            BSc in Computing, Pine College, 2023.\n";
        assert_eq!(completed_degree(bare_year, false, letter), None);
        let non_degree = "# Nora Linden\n\n## Education\n\n\
            ### Coding Bootcamp - Pine College\n\
            2020 - 2024\n";
        assert_eq!(completed_degree(non_degree, false, letter), None);
    }

    #[test]
    fn german_most_recent_uses_latest_closed_role_with_german_months() {
        let cv = "# Alex Example\n\n## Berufserfahrung\n\n\
            ### Frontend-Entwicklerin – Cedar Works\n\
            März 2025 – Juni 2026\n\n\
            - Entwickelte Rust-Werkzeuge.\n\n\
            ### Werkstudentin – Elm Labs\n\
            Januar 2024 – Februar 2025\n\n\
            - Dokumentierte Rust-Werkzeuge.\n";
        let expected = Some((
            "Frontend-Entwicklerin".to_owned(),
            "Cedar Works".to_owned(),
            "März 2025 – Juni 2026".to_owned(),
        ));
        assert_eq!(most_recent(cv, true), expected);
        // ASCII-folded umlauts parse as the same German month.
        assert_eq!(
            most_recent(&cv.replace("März", "Maerz"), true),
            Some((
                "Frontend-Entwicklerin".to_owned(),
                "Cedar Works".to_owned(),
                "Maerz 2025 – Juni 2026".to_owned(),
            ))
        );
    }

    #[test]
    fn english_most_recent_uses_latest_closed_role() {
        let cv = en_cv(
            "### Senior Developer – Cedar Works\n\
             March 2025 – June 2026\n\n\
             - Built Rust tools.\n\n\
             ### Developer – Elm Labs\n\
             2022 - 2024\n\n\
             - Maintained services.\n",
        );
        assert_eq!(
            most_recent(&cv, false),
            Some((
                "Senior Developer".to_owned(),
                "Cedar Works".to_owned(),
                "March 2025 – June 2026".to_owned(),
            ))
        );
    }

    #[test]
    fn most_recent_skips_missing_dates() {
        let cv = en_cv(
            "### Senior Developer - Cedar Works\n\n\
             - Built Rust tools.\n\n\
             ### Developer - Elm Labs\n\
             2022 - 2024\n\n\
             - Maintained services.\n",
        );
        assert_eq!(most_recent(&cv, false), None);
    }

    #[test]
    fn most_recent_skips_reversed_dates() {
        let cv = en_cv(
            "### Developer - Cedar Works\n\
             June 2026 – March 2025\n\n\
             - Built Rust tools.\n",
        );
        assert_eq!(most_recent(&cv, false), None);
    }

    #[test]
    fn most_recent_skips_tied_latest_end_dates() {
        let cv = en_cv(
            "### Senior Developer - Cedar Works\n\
             March 2025 – June 2026\n\n\
             - Built Rust tools.\n\n\
             ### Developer - Elm Labs\n\
             2024 – June 2026\n\n\
             - Maintained services.\n",
        );
        assert_eq!(most_recent(&cv, false), None);
    }

    #[test]
    fn most_recent_skips_year_only_against_month_end_dates() {
        let cv = en_cv(
            "### Senior Developer - Cedar Works\n\
             2025 - 2026\n\n\
             - Built Rust tools.\n\n\
             ### Developer - Elm Labs\n\
             January 2026 – June 2026\n\n\
             - Maintained services.\n",
        );
        assert_eq!(most_recent(&cv, false), None);
    }

    #[test]
    fn most_recent_skips_unparsable_title_or_company() {
        let cv = en_cv(
            "### Senior Developer\n\
             March 2025 – June 2026\n\n\
             - Built Rust tools.\n\n\
             ### Developer - Elm Labs\n\
             2022 - 2024\n\n\
             - Maintained services.\n",
        );
        assert_eq!(most_recent(&cv, false), None);
    }

    #[test]
    fn most_recent_ignores_older_unparsable_entry() {
        let cv = en_cv(
            "### Senior Developer - Cedar Works\n\
             March 2025 – June 2026\n\n\
             - Built Rust tools.\n\n\
             ### Working Student\n\
             January 2022 – December 2024\n\n\
             - Maintained services.\n",
        );
        assert_eq!(
            most_recent(&cv, false),
            Some((
                "Senior Developer".to_owned(),
                "Cedar Works".to_owned(),
                "March 2025 – June 2026".to_owned(),
            ))
        );
    }

    #[test]
    fn most_recent_skips_when_a_job_is_current() {
        let cv = en_cv(
            "### Senior Developer - Cedar Works\n\
             March 2025 – present\n\n\
             - Built Rust tools.\n\n\
             ### Developer - Elm Labs\n\
             2022 - 2024\n\n\
             - Maintained services.\n",
        );
        assert_eq!(most_recent(&cv, false), None);
    }
}
