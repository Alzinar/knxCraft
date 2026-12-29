use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use knx_project::{Error, ProjectFile};
use knx_report::{Language, html};

const USAGE: &str = "\
knx-report <project.knxproj> [--reference <original.knxproj>] [--language de|en] [--output <file.html>]

de: Schreibt die Geräteparameter als HTML-Seite. Mit --reference werden Änderungen markiert.
en: Writes the device parameters as an HTML page. With --reference, changes are marked.";

struct Options {
    project: PathBuf,
    reference: Option<PathBuf>,
    language: Language,
    output: PathBuf,
}

fn options(arguments: impl Iterator<Item = std::ffi::OsString>) -> Option<Options> {
    let mut arguments = arguments;
    let (mut project, mut reference, mut output) = (None, None, None);
    let mut language = Language::English;
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--reference") => reference = Some(PathBuf::from(arguments.next()?)),
            Some("--output") => output = Some(PathBuf::from(arguments.next()?)),
            Some("--language") => language = arguments.next()?.to_str()?.parse().ok()?,
            Some(text) if text.starts_with("--") => return None,
            _ if project.is_none() => project = Some(PathBuf::from(argument)),
            _ => return None,
        }
    }
    let project = project?;
    Some(Options {
        output: output.unwrap_or_else(|| project.with_extension("knxproj.html")),
        project,
        reference,
        language,
    })
}

fn main() -> ExitCode {
    let Some(options) = options(std::env::args_os().skip(1)) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(&options) {
        Ok(()) => {
            println!("{}", options.output.display());
            ExitCode::SUCCESS
        }
        Err((path, error)) => {
            eprintln!("{}: {}", path.display(), message(&error, options.language));
            ExitCode::FAILURE
        }
    }
}

fn run(options: &Options) -> Result<(), (PathBuf, Error)> {
    let open = |path: &PathBuf| open(path, options.language).map_err(|error| (path.clone(), error));
    let project = open(&options.project)?;
    let reference = options.reference.as_ref().map(open).transpose()?;
    let page = html(&project, reference.as_ref(), options.language, &today())
        .map_err(|error| (options.project.clone(), error))?;
    std::fs::write(&options.output, page)
        .map_err(|error| (options.output.clone(), Error::Io(error.to_string())))
}

/// Opens a project and asks for the password if it has one.
///
/// It is not an option, because the command line stays in the history.
fn open(path: &Path, language: Language) -> Result<ProjectFile, Error> {
    match ProjectFile::open(path) {
        Err(Error::PasswordProtected) => {
            let question = match language {
                Language::English => "password (visible while typing)",
                Language::German => "Passwort (beim Tippen sichtbar)",
            };
            eprint!("{}: {question}: ", path.display());
            let mut password = String::new();
            std::io::stdin()
                .read_line(&mut password)
                .map_err(|error| Error::Io(error.to_string()))?;
            ProjectFile::open_with_password(path, password.trim_end_matches(['\r', '\n']))
        }
        result => result,
    }
}

fn message(error: &Error, language: Language) -> String {
    if language == Language::English {
        return error.to_string();
    }
    match error {
        Error::Io(detail) => format!("Zugriff auf die Datei fehlgeschlagen: {detail}"),
        Error::NotAProject => "Das ist kein ETS-Projekt.".to_owned(),
        Error::PasswordProtected => "Das Projekt ist mit einem Passwort geschützt.".to_owned(),
        Error::WrongPassword => "Das Passwort ist falsch.".to_owned(),
        other => format!("Das Projekt kann nicht gelesen werden: {other}"),
    }
}

/// Current date in UTC as `2026-12-29`.
fn today() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let (year, month, day) = date(seconds / 86_400);
    format!("{year}-{month:02}-{day:02}")
}

/// Year, month and day from the number of days since 1970-01-01.
fn date(mut days: u64) -> (u64, u64, u64) {
    let is_leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut year = 1970;
    while days >= 365 + u64::from(is_leap(year)) {
        days -= 365 + u64::from(is_leap(year));
        year += 1;
    }
    let february = 28 + u64::from(is_leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    (year, month, days + 1)
}

#[cfg(test)]
mod tests {
    use super::date;

    #[test]
    fn dates() {
        assert_eq!(date(0), (1970, 1, 1));
        assert_eq!(date(11_016), (2000, 2, 29));
        assert_eq!(date(20_453), (2025, 12, 31));
        assert_eq!(date(20_816), (2026, 12, 29));
    }
}
