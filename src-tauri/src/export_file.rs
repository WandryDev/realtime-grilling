//! Files Grill writes into folders of the manager: the project's brief
//! (projects-people-brief design.md, decision 9) and the transcript of a
//! call (transcript-export design.md, decision 5).
//!
//! A new file never takes the place of an existing one: the next free
//! number is used instead. Only [`replace`] writes over a file, the one the
//! manager agreed to replace.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use crate::{
    error::{CommandError, CommandResult},
    storage::new_id,
};

/// Characters Windows or macOS do not take in a file name.
const FORBIDDEN: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
/// How many numbered names are tried before giving up.
pub const MAX_COPIES: u32 = 999;
/// The longest name before its extension, the number included: with an
/// ordinary folder it fits into the 260 characters of a Windows path.
const MAX_STEM: usize = 150;

/// `text` as a part of a file name, without what Windows and macOS forbid:
/// `<>:"/\|?*`, control characters, and dots or spaces at its ends. Runs of
/// spaces become one. May be empty.
pub fn clean_name(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .filter(|char| !char.is_control() && !FORBIDDEN.contains(char))
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    trim(&cleaned).to_owned()
}

fn trim(text: &str) -> &str {
    text.trim_matches(|char: char| char == '.' || char.is_whitespace())
}

/// `<stem>.md`, `<stem> (2).md`…, the stem cut from its end so the name
/// fits [`MAX_STEM`]. `stem` is made of [`clean_name`] parts.
pub fn numbered(stem: &str, copy: u32) -> String {
    let number = if copy == 1 {
        String::new()
    } else {
        format!(" ({copy})")
    };
    let room = MAX_STEM - number.chars().count();
    if stem.chars().count() <= room {
        return format!("{stem}{number}.md");
    }
    let cut: String = stem.chars().take(room).collect();
    // «2026-12-16 14-05 Проект —» has lost its whole title.
    let cut = cut.trim_end_matches(|char: char| matches!(char, '.' | '—') || char.is_whitespace());
    format!("{cut}{number}.md")
}

/// What [`write_new`] says when it refuses.
pub struct Refusals {
    /// After «… — ссылка на другой файл, ».
    pub link: &'static str,
    /// Every number up to [`MAX_COPIES`] is taken.
    pub full: String,
}

fn cannot(path: &Path, error: &io::Error) -> CommandError {
    CommandError::external(format!("Не удалось записать {}: {error}", path.display()))
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// Creates `path` and fills it; an existing file is an `AlreadyExists`
/// error and stays as it is. A file that could not be filled is removed.
fn create(path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    // `create_new` never truncates a file and never follows a symlink.
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let filled = fill(&mut file).and_then(|()| file.sync_all());
    // Windows does not remove an open file.
    drop(file);
    if filled.is_err()
        && let Err(error) = fs::remove_file(path)
    {
        eprintln!(
            "grill: could not remove the unfinished {}: {error}",
            path.display()
        );
    }
    filled
}

/// Writes `contents` into a new file `name(1)` in `folder`, `name(2)` and
/// so on when the name is taken. A symlink at a name is refused
/// (`Invalid`): it would point the export somewhere else.
pub fn write_new(
    folder: &Path,
    name: impl Fn(u32) -> String,
    contents: &str,
    refusals: &Refusals,
) -> CommandResult<PathBuf> {
    for copy in 1..=MAX_COPIES {
        let path = folder.join(name(copy));
        match create(&path, |file| file.write_all(contents.as_bytes())) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if is_link(&path) {
                    return Err(CommandError::invalid(format!(
                        "{} — ссылка на другой файл, {}",
                        path.display(),
                        refusals.link
                    )));
                }
            }
            Err(error) => return Err(cannot(&path, &error)),
        }
    }
    Err(CommandError::invalid(refusals.full.clone()))
}

/// The name [`write_new`] would take now: the first free one.
pub fn free_name(folder: &Path, name: impl Fn(u32) -> String) -> String {
    (1..=MAX_COPIES)
        .map(&name)
        .find(|name| fs::symlink_metadata(folder.join(name)).is_err())
        .unwrap_or_else(|| name(1))
}

/// Writes `contents` to `path`, over the file there if there is one: the
/// text goes into a temporary file next to it, which then takes its place,
/// so a failure leaves the previous file whole. A path without a file is
/// written directly: macOS allows the app the file picked in the dialog,
/// not always its folder.
pub fn replace(path: &Path, contents: &str) -> CommandResult<()> {
    replace_with(path, |file| file.write_all(contents.as_bytes()))
}

fn replace_with(path: &Path, fill: impl Fn(&mut File) -> io::Result<()>) -> CommandResult<()> {
    match create(path, &fill) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(cannot(path, &error)),
    }
    if is_link(path) {
        return Err(CommandError::invalid(format!(
            "{} — ссылка на другой файл, она не заменена",
            path.display()
        )));
    }
    let temporary = path.with_file_name(format!(".grill-{}.tmp", new_id()));
    create(&temporary, &fill).map_err(|error| cannot(path, &error))?;
    fs::rename(&temporary, path).map_err(|error| {
        if let Err(error) = fs::remove_file(&temporary) {
            eprintln!("grill: could not remove {}: {error}", temporary.display());
        }
        cannot(path, &error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusals() -> Refusals {
        Refusals {
            link: "файл не записан",
            full: "всё занято".to_owned(),
        }
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn half(file: &mut File) -> io::Result<()> {
        file.write_all("полови".as_bytes())?;
        Err(io::Error::from(io::ErrorKind::StorageFull))
    }

    /// `transcript-export`, «Запрещённые символы».
    #[test]
    fn a_name_drops_what_windows_and_macos_forbid() {
        assert_eq!(clean_name("CRM: импорт/экспорт?"), "CRM импортэкспорт");
        assert_eq!(clean_name("  a \n b\u{7}. "), "a b");
        assert_eq!(clean_name(" ..?? "), "");
    }

    #[test]
    fn a_long_name_is_cut_from_its_end() {
        let chars = |name: &str| name.strip_suffix(".md").unwrap().chars().count();
        assert_eq!(numbered("Короткое", 1), "Короткое.md");
        assert_eq!(numbered("Короткое", 12), "Короткое (12).md");

        let long = format!("2026-12-16 14-05 Обменник — {}", "я".repeat(300));
        let name = numbered(&long, 1);
        assert_eq!(chars(&name), MAX_STEM);
        assert!(name.starts_with("2026-12-16 14-05 Обменник — яя"));
        let second = numbered(&long, 2);
        assert_eq!(chars(&second), MAX_STEM);
        assert!(second.ends_with("я (2).md"), "{second}");

        // The title goes first, then the project; no dash is left hanging.
        let project = "п".repeat(MAX_STEM - 2);
        assert_eq!(
            numbered(&format!("{project} — Название"), 1),
            format!("{project}.md")
        );
    }

    /// `transcript-export`, «Имя занято».
    #[test]
    fn a_taken_name_gets_a_number_and_the_file_stays() {
        let folder = tempfile::tempdir().unwrap();
        let name = |copy| numbered("Звонок", copy);
        fs::write(folder.path().join("Звонок.md"), "прежний").unwrap();
        assert_eq!(free_name(folder.path(), name), "Звонок (2).md");

        let second = write_new(folder.path(), name, "новый", &refusals()).unwrap();
        assert_eq!(second, folder.path().join("Звонок (2).md"));
        assert_eq!(fs::read_to_string(second).unwrap(), "новый");
        assert_eq!(
            fs::read_to_string(folder.path().join("Звонок.md")).unwrap(),
            "прежний"
        );
        assert_eq!(free_name(folder.path(), name), "Звонок (3).md");
    }

    /// `transcript-export`, «На диске кончилось место».
    #[test]
    fn a_failed_write_leaves_no_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Звонок.md");
        assert!(create(&path, half).is_err());
        assert!(names(folder.path()).is_empty());

        let missing = folder.path().join("нет").join("Звонок.md");
        assert!(matches!(
            replace(&missing, "текст"),
            Err(CommandError::External { .. })
        ));
    }

    #[test]
    fn replace_takes_the_place_of_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Звонок.md");
        replace(&path, "первый").unwrap();
        replace(&path, "второй").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "второй");
        assert_eq!(names(folder.path()), ["Звонок.md"]);
    }

    #[test]
    fn a_failed_replace_leaves_the_previous_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Звонок.md");
        fs::write(&path, "прежний").unwrap();
        assert!(replace_with(&path, half).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "прежний");
        assert_eq!(names(folder.path()), ["Звонок.md"]);

        // The rename itself fails: a folder has the name.
        let taken = folder.path().join("Папка.md");
        fs::create_dir(&taken).unwrap();
        fs::write(taken.join("файл"), "").unwrap();
        assert!(replace(&taken, "текст").is_err());
        assert_eq!(names(folder.path()), ["Звонок.md", "Папка.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("важный файл");
        fs::write(&target, "не трогать").unwrap();
        let link = folder.path().join("Звонок.md");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let name = |copy| numbered("Звонок", copy);
        for refused in [
            write_new(folder.path(), name, "текст", &refusals()).map(|_| ()),
            replace(&link, "текст"),
        ] {
            assert!(
                matches!(refused, Err(CommandError::Invalid { .. })),
                "{refused:?}"
            );
        }
        assert_eq!(fs::read_to_string(&target).unwrap(), "не трогать");
        assert_eq!(names(folder.path()), ["Звонок.md", "важный файл"]);
    }
}
