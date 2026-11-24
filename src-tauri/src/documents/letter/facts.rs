//! Only parse explicit English associations; leave unfamiliar entries alone.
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
    entry
        .lines
        .iter()
        .take_while(|line| !matches!(line, Line::Bullet(..)))
        .filter(|line| matches!(line, Line::Text(_)))
}

pub(super) fn job_slots(entry: &Entry) -> Option<[Slot; 3]> {
    let [title, employer] = role(entry)?.slots();
    let mut lines = metadata(entry);
    let period_line = lines.next()?;
    let period = emphasized(period_line.text()?);
    period_bounds(period)?;
    if lines.any(|line| {
        line.text()
            .is_some_and(|text| period_bounds(emphasized(text)).is_some())
    }) {
        return None;
    }
    Some([title, employer, cv_slot(period, period_line.markdown())])
}

pub(super) fn current_job(cv: &Cv) -> Option<(Role<'_>, &str)> {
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
                primary |= text.eq_ignore_ascii_case("primary role");
                if is_current(text) {
                    current = Some(line.markdown());
                } else if let Some((_, end)) = period_bounds(text) {
                    if is_current(end) {
                        current = Some(line.markdown());
                    } else {
                        ended = true;
                    }
                }
            }
            Some((primary, role(entry), current?, ended))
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

fn period_bounds(text: &str) -> Option<(&str, &str)> {
    RANGE.iter().find_map(|separator| {
        let (start, end) = text.split_once(separator)?;
        let (start, end) = (start.trim(), end.trim());
        (date(start) && (date(end) || is_current(end))).then_some((start, end))
    })
}

fn is_current(text: &str) -> bool {
    ["present", "current", "now"]
        .iter()
        .any(|status| text.eq_ignore_ascii_case(status))
}

fn date(text: &str) -> bool {
    let year = |value: &str| value.len() == 4 && value.bytes().all(|b| b.is_ascii_digit());
    let month =
        |value: &str| value.len() <= 2 && value.parse::<u8>().is_ok_and(|m| (1..=12).contains(&m));
    year(text)
        || text
            .split_once('/')
            .is_some_and(|(m, y)| month(m) && year(y))
        || text
            .split_once('-')
            .is_some_and(|(y, m)| year(y) && month(m))
        || text
            .split_once(' ')
            .is_some_and(|(name, y)| year(y) && name.parse::<chrono::Month>().is_ok())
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
pub(super) fn highest_completed_degree(cv: &Cv) -> Option<Degree<'_>> {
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
            {
                continue;
            }
            let complete = ["completed", "awarded", "graduated"].iter().any(|marker| {
                status == *marker
                    || status
                        .strip_prefix(marker)
                        .and_then(|rest| rest.strip_prefix(" in "))
                        .is_some_and(date)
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
