//! Only parse explicit associations; leave unfamiliar entries alone.
use super::{cv_slot, Cv, Entry, Line, SectionKind, Slot};
use crate::documents::Content;

const RANGE: &[&str] = &[" - ", " – ", " — ", "–", "—", " to "];

pub(super) struct Role<'a> {
    title: &'a str,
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

fn role(entry: &Entry) -> Option<Role<'_>> {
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

pub(super) fn current_job(cv: &Cv, german: bool) -> Option<(Role<'_>, &str)> {
    let jobs = cv
        .sections
        .iter()
        .filter(|s| s.kind == SectionKind::Experience)
        .filter_map(|section| match &section.content {
            Content::Entries { entries, .. } => Some(entries),
            _ => None,
        })
        .flatten()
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
            let role = if german && entry.unparsed_german {
                None
            } else {
                role(entry)
            };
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

struct Date {
    year: u16,
    month: Option<u8>,
}

impl Date {
    fn is_after(self, other: Self) -> bool {
        // A year-only endpoint provides no basis for ordering months in that year.
        self.year > other.year
            || (self.year == other.year && self.month.zip(other.month).is_some_and(|(a, b)| a > b))
    }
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
        (
            year(y)?,
            Some(name.parse::<chrono::Month>().ok()?.number_from_month() as u8),
        )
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

// Accept a comma-delimited statement or a Markdown entry with a dedicated
// status line. A date alone isn't a completion marker.
pub(super) fn highest_completed_degree(cv: &Cv, german: bool) -> Option<Degree<'_>> {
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
            let (degree, institution, status, status_line) =
                if let Some((degree, rest)) = text.split_once(',') {
                    let (institution, status) = rest.split_once(',').unwrap_or(("", ""));
                    (degree, institution.trim(), status, line.markdown())
                } else if let Line::Heading(..) = line {
                    let (degree, institution) =
                        association(text, &[" - ", " – ", " — ", " at "]).unwrap_or((text, ""));
                    let detail = lines[index + 1..].iter().find(|line| line.text().is_some());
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
            let status = status.trim().to_ascii_lowercase();
            let status = status.split('.').next().map_or("", str::trim);
            if matches!(status, "in progress" | "ongoing" | "not completed")
                || status.starts_with("expected ")
                || (german && matches!(status, "laufend" | "nicht abgeschlossen"))
                || (german && status.starts_with("voraussichtlich "))
            {
                continue;
            }
            let markers: &[&str] = if german {
                &["abschluss", "abgeschlossen"]
            } else {
                &["completed", "awarded", "graduated"]
            };
            let complete = markers.iter().any(|marker| {
                status == *marker
                    || status
                        .strip_prefix(marker)
                        .and_then(|rest| rest.strip_prefix(if german { " " } else { " in " }))
                        .and_then(date)
                        .is_some()
            });
            candidates.push((
                rank,
                (complete && institution.chars().any(char::is_alphabetic)).then_some(Degree {
                    name: degree,
                    institution,
                    line: line.markdown(),
                    status_line,
                    uses_an,
                }),
            ));
        }
    }
    let highest = candidates.iter().map(|(rank, _)| *rank).max()?;
    let mut highest = candidates.into_iter().filter(|(rank, _)| *rank == highest);
    let (_, first) = highest.next()?;
    let first = first?;
    highest
        .all(|(_, candidate)| {
            candidate.is_some_and(|candidate| {
                (candidate.name, candidate.institution) == (first.name, first.institution)
            })
        })
        .then_some(first)
}
