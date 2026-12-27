use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
}

pub fn markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

pub fn resolve_wikilink(document: &Path, encoded_target: &str) -> io::Result<PathBuf> {
    let target = percent_decode_str(encoded_target)
        .decode_utf8()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let relative = Path::new(target.trim());
    if relative.as_os_str().is_empty() || relative.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "마크다운 링크 경로가 올바르지 않습니다.",
        ));
    }

    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "마크다운 링크는 현재 문서 폴더 안의 경로만 사용할 수 있습니다.",
            ));
        };
        let name = name.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "마크다운 파일 이름이 올바르지 않습니다.",
            )
        })?;
        validate_name(name).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    }

    let mut relative = relative.to_path_buf();
    if !markdown(&relative) {
        let name = relative
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "마크다운 파일 이름이 올바르지 않습니다.",
                )
            })?;
        relative.set_file_name(format!("{name}.md"));
    }
    if !markdown(&relative) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "위키 링크는 .md 마크다운 문서만 열 수 있습니다.",
        ));
    }

    let parent = document.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "문서의 상위 폴더가 없습니다.")
    })?;
    let path = parent.join(&relative);
    let mut current = parent.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "마크다운 링크 경로가 올바르지 않습니다.",
            ));
        };
        current.push(name);
        let metadata = fs::symlink_metadata(&current)?;
        if metadata.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "심볼릭 링크를 통한 마크다운 열기는 지원하지 않습니다.",
            ));
        }
        let is_last = current == path;
        if (is_last && !metadata.file_type().is_file())
            || (!is_last && !metadata.file_type().is_dir())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "위키 링크 대상은 마크다운 파일이 아닙니다.",
            ));
        }
    }
    Ok(path)
}

pub fn find_wikilink_matches(
    document: &Path,
    root: &Path,
    encoded_target: &str,
) -> io::Result<Vec<PathBuf>> {
    let target = percent_decode_str(encoded_target)
        .decode_utf8()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let relative = Path::new(target.trim());
    if relative.as_os_str().is_empty() || relative.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "마크다운 링크 경로가 올바르지 않습니다.",
        ));
    }

    let components = relative.components().collect::<Vec<_>>();
    for component in &components {
        let Component::Normal(name) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "마크다운 링크는 작업 폴더 안의 경로만 사용할 수 있습니다.",
            ));
        };
        let name = name.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "마크다운 파일 이름이 올바르지 않습니다.",
            )
        })?;
        validate_name(name).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    }

    if components.len() != 1 {
        return resolve_wikilink(document, encoded_target).map(|path| vec![path]);
    }

    let name = components[0].as_os_str().to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "마크다운 파일 이름이 올바르지 않습니다.",
        )
    })?;
    let name_path = Path::new(name);
    let expected_stem = if markdown(name_path) {
        name_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(name)
    } else {
        name
    };

    fn visit(directory: &Path, expected_stem: &str, result: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                visit(&path, expected_stem, result)?;
            } else if kind.is_file()
                && markdown(&path)
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem.eq_ignore_ascii_case(expected_stem))
            {
                result.push(path);
            }
        }
        Ok(())
    }

    let mut matches = Vec::new();
    visit(root, expected_stem, &mut matches)?;
    matches.sort();
    Ok(matches)
}

pub fn entries(directory: &Path) -> io::Result<Vec<Entry>> {
    let mut result = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        let is_attachment = directory
            .file_name()
            .is_some_and(|name| name == "attachments");
        if kind.is_dir() || (kind.is_file() && (markdown(&path) || is_attachment)) {
            result.push(Entry {
                path,
                directory: kind.is_dir(),
            });
        }
    }
    result.sort_by(|a, b| {
        b.directory.cmp(&a.directory).then_with(|| {
            a.path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
                .cmp(
                    &b.path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase(),
                )
                .then_with(|| a.path.cmp(&b.path))
        })
    });
    Ok(result)
}

pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
    {
        return Err("이름에 경로 구분자, 예약 문자 또는 끝의 공백/점을 사용할 수 없습니다.");
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        return Err("운영체제에서 예약한 이름은 사용할 수 없습니다.");
    }
    Ok(())
}

pub fn file_name(name: &str) -> Result<String, &'static str> {
    validate_name(name)?;
    let mut name = name.to_owned();
    if Path::new(&name).extension().is_none() {
        name.push_str(".md");
    }
    if !markdown(Path::new(&name)) {
        return Err("마크다운 파일 이름은 .md로 끝나야 합니다.");
    }
    Ok(name)
}

pub fn create_file(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).create_new(true).open(path)?;
    Ok(())
}

pub fn rename(source: &Path, destination: &Path) -> io::Result<()> {
    if source == destination {
        return Ok(());
    }
    match destination.symlink_metadata() {
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "같은 이름이 이미 있습니다.",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::rename(source, destination)
}

pub fn save(path: &Path, original: &str, contents: &str) -> io::Result<()> {
    let current = fs::read_to_string(path)?;
    if current != original {
        return Err(io::Error::other(
            "파일이 외부에서 변경되었습니다. 덮어쓰지 않았습니다.",
        ));
    }
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "파일의 상위 폴더가 없습니다.")
    })?;
    let permissions = fs::metadata(path)?.permissions();
    if permissions.readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "읽기 전용 파일입니다.",
        ));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(contents.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.as_file().set_permissions(permissions)?;
    if fs::read_to_string(path)? != original {
        return Err(io::Error::other("저장 중 파일이 변경되었습니다."));
    }
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

pub fn remove(path: &Path, directory: bool) -> io::Result<()> {
    if directory {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

pub fn open_regular_file(path: &Path) -> io::Result<File> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "일반 파일만 사용할 수 있습니다.",
        ));
    }
    File::open(path)
}

fn attachment_directory(document: &Path, create: bool) -> io::Result<PathBuf> {
    let parent = document.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "문서의 상위 폴더가 없습니다.")
    })?;
    let directory = parent.join("attachments");
    if create {
        match fs::create_dir(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    if !fs::symlink_metadata(&directory)?.file_type().is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "첨부 폴더가 일반 폴더가 아닙니다.",
        ));
    }
    Ok(directory)
}

pub fn attachment_path(document: &Path, destination: &str) -> io::Result<PathBuf> {
    let encoded = destination.strip_prefix("attachments/").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "지원하지 않는 첨부 경로입니다.",
        )
    })?;
    let name = percent_decode_str(encoded)
        .decode_utf8()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    validate_name(&name).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    Ok(attachment_directory(document, false)?.join(name.as_ref()))
}

pub fn read_attachment(document: &Path, destination: &str) -> io::Result<File> {
    open_regular_file(&attachment_path(document, destination)?)
}

pub fn attachment_for_viewing(document: &Path, destination: &str) -> io::Result<PathBuf> {
    let path = attachment_path(document, destination)?;
    attachment_file_for_viewing(&path)
}

pub fn attachment_file_for_viewing(path: &Path) -> io::Result<PathBuf> {
    let supported = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            [
                "txt", "md", "log", "csv", "tsv", "json", "xml", "yaml", "yml", "pdf", "epub",
                "rtf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "png",
                "jpg", "jpeg", "gif", "webp", "bmp", "ico", "mp3", "wav", "mp4", "mov", "webm",
            ]
            .iter()
            .any(|supported| extension.eq_ignore_ascii_case(supported))
        });
    if !supported {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "지원하지 않는 형식입니다. 실행 파일은 열 수 없으며, 필요한 경우 다른 이름으로 저장해 주세요.",
        ));
    }
    open_regular_file(path)?;
    Ok(path.to_path_buf())
}

pub fn is_preview_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg", "gif", "webp", "bmp"]
                .iter()
                .any(|supported| extension.eq_ignore_ascii_case(supported))
        })
}

pub fn copy_attachment(document: &Path, source: &Path) -> io::Result<String> {
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "파일 이름이 올바른 UTF-8이 아닙니다.",
            )
        })?;
    validate_name(name).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let mut input = open_regular_file(source)?;
    let directory = attachment_directory(document, true)?;
    let mut temporary = tempfile::NamedTempFile::new_in(&directory)?;
    io::copy(&mut input, &mut temporary)?;
    temporary.as_file().sync_all()?;
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(name);
    let extension = source.extension().and_then(|ext| ext.to_str());
    for number in 0..100_000 {
        let candidate = if number == 0 {
            name.to_owned()
        } else if let Some(extension) = extension {
            format!("{stem} ({number}).{extension}")
        } else {
            format!("{stem} ({number})")
        };
        match temporary.persist_noclobber(directory.join(&candidate)) {
            Ok(_) => {
                let mut label = String::new();
                for character in candidate.chars() {
                    if character.is_ascii_punctuation() {
                        label.push('\\');
                    }
                    label.push(character);
                }
                let prefix = if is_preview_image(source) { "!" } else { "" };
                return Ok(format!(
                    "{prefix}[{label}](attachments/{})",
                    utf8_percent_encode(&candidate, NON_ALPHANUMERIC)
                ));
            }
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                temporary = error.file;
            }
            Err(error) => return Err(error.error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "사용 가능한 첨부 파일 이름이 없습니다.",
    ))
}

pub fn save_attachment(document: &Path, destination: &str, target: &Path) -> io::Result<()> {
    let mut source = read_attachment(document, destination)?;
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "저장할 폴더가 없습니다."))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    io::copy(&mut source, &mut temporary)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(target)
        .map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names_and_markdown_extension() {
        assert_eq!(file_name("메모").unwrap(), "메모.md");
        assert_eq!(file_name("note.MD").unwrap(), "note.MD");
        for name in ["../bad", "sub\\file", "CON.md", "x.", "x ", "a.txt"] {
            assert!(file_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn creates_without_overwriting_and_saves_without_losing_external_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        create_file(&path).unwrap();
        assert_eq!(
            create_file(&path).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        save(&path, "", "# hello").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "# hello");
        fs::write(&path, "external").unwrap();
        assert!(save(&path, "# hello", "mine").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "external");
    }

    #[test]
    fn rename_refuses_existing_destination_and_delete_only_empty_directory() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("a.md");
        let second = dir.path().join("b.md");
        fs::write(&first, "first").unwrap();
        fs::write(&second, "second").unwrap();
        assert!(rename(&first, &second).is_err());
        assert_eq!(fs::read_to_string(&second).unwrap(), "second");
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("hidden.txt"), "keep").unwrap();
        assert!(remove(&folder, true).is_err());
        assert!(folder.join("hidden.txt").exists());
    }

    #[test]
    fn lists_directories_and_markdown_files_only() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("docs")).unwrap();
        fs::write(dir.path().join("a.MD"), "").unwrap();
        fs::write(dir.path().join("b.txt"), "").unwrap();
        let result = entries(dir.path()).unwrap();
        assert_eq!(result.len(), 2);
        assert!(result[0].directory);
        assert_eq!(result[1].path.file_name().unwrap(), "a.MD");
    }

    #[test]
    fn lists_all_files_inside_attachment_folders() {
        let dir = tempfile::tempdir().unwrap();
        let attachments = dir.path().join("attachments");
        fs::create_dir(&attachments).unwrap();
        fs::write(attachments.join("image.png"), b"image").unwrap();
        fs::write(attachments.join("document.pdf"), b"pdf").unwrap();
        fs::write(dir.path().join("hidden.txt"), b"text").unwrap();

        let result = entries(&attachments).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(
            result
                .iter()
                .map(|entry| entry.path.file_name().unwrap().to_string_lossy())
                .collect::<Vec<_>>(),
            ["document.pdf", "image.png"]
        );
        assert_eq!(entries(dir.path()).unwrap().len(), 1);
    }

    #[test]
    fn resolves_wikilinks_relative_to_the_current_document() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("notes");
        fs::create_dir(&folder).unwrap();
        let document = folder.join("current.md");
        let target = folder.join("Page One.md");
        fs::write(&target, "# Page One").unwrap();

        assert_eq!(resolve_wikilink(&document, "Page%20One").unwrap(), target);
        assert!(resolve_wikilink(&document, "%2E%2E%2Foutside").is_err());
        assert!(resolve_wikilink(&document, "missing").is_err());

        let dotted_target = folder.join("01. 메모.md");
        fs::write(&dotted_target, "# 메모").unwrap();
        assert_eq!(
            resolve_wikilink(&document, "01.%20메모").unwrap(),
            dotted_target
        );
    }

    #[test]
    fn searches_bare_wikilinks_across_nested_folders() {
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("current.md");
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        let first_match = first.join("Page One.md");
        let second_match = second.join("Page One.md");
        let unique_match = second.join("Unique.md");
        let dotted_match = second.join("01. 메모.md");
        fs::write(&first_match, "").unwrap();
        fs::write(&second_match, "").unwrap();
        fs::write(&unique_match, "").unwrap();
        fs::write(&dotted_match, "").unwrap();
        fs::write(second.join("Page One.txt"), "").unwrap();

        assert_eq!(
            find_wikilink_matches(&document, dir.path(), "Page%20One").unwrap(),
            [first_match.clone(), second_match]
        );
        assert_eq!(
            find_wikilink_matches(&document, dir.path(), "Unique.md").unwrap(),
            [unique_match]
        );
        assert_eq!(
            find_wikilink_matches(&document, dir.path(), "01.%20메모").unwrap(),
            [dotted_match]
        );
        assert_eq!(
            find_wikilink_matches(&document, dir.path(), "first%2FPage%20One").unwrap(),
            [first_match]
        );
        assert!(find_wikilink_matches(&document, dir.path(), "%2E%2E%2Foutside").is_err());
    }

    #[test]
    fn attachments_encode_names_and_never_overwrite_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("note.md");
        let source_dir = tempfile::tempdir().unwrap();
        let source = source_dir.path().join("한글 # (1)[x].png");
        fs::write(&source, b"first").unwrap();
        let first = copy_attachment(&document, &source).unwrap();
        fs::write(&source, b"second").unwrap();
        let second = copy_attachment(&document, &source).unwrap();
        assert!(first.starts_with("!["));
        let destination = first
            .split("](attachments/")
            .nth(1)
            .unwrap()
            .trim_end_matches(')');
        let destination = format!("attachments/{destination}");
        assert_eq!(
            fs::read(attachment_path(&document, &destination).unwrap()).unwrap(),
            b"first"
        );
        assert!(second.contains("%20%281%29%2Epng"));
        assert_eq!(
            fs::read(dir.path().join("attachments").join("한글 # (1)[x] (1).png")).unwrap(),
            b"second"
        );
    }

    #[test]
    fn attachment_paths_and_downloads_are_safe() {
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("note.md");
        let source = dir.path().join("source.txt");
        fs::write(&source, b"data").unwrap();
        let markdown = copy_attachment(&document, &source).unwrap();
        assert!(markdown.starts_with('['));
        let destination = "attachments/source%2Etxt";
        assert!(attachment_path(&document, "attachments/%2E%2E%5Csource%2Etxt").is_err());
        assert!(attachment_path(&document, "other/source.txt").is_err());
        let target = dir.path().join("saved.txt");
        save_attachment(&document, destination, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"data");
        assert_eq!(
            save_attachment(&document, destination, &target)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&target).unwrap(), b"data");
        assert!(
            save_attachment(
                &document,
                "attachments/missing",
                &dir.path().join("missing.txt")
            )
            .is_err()
        );
        assert!(!dir.path().join("missing.txt").exists());
    }

    #[test]
    fn viewing_attachment_checks_format_path_and_file_existence() {
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("note.md");
        let attachments = dir.path().join("attachments");
        fs::create_dir(&attachments).unwrap();
        fs::write(attachments.join("한글 #.PDF"), b"content").unwrap();
        fs::write(attachments.join("run.exe"), b"not a program").unwrap();
        assert_eq!(
            attachment_for_viewing(&document, "attachments/%ED%95%9C%EA%B8%80%20%23%2EPDF")
                .unwrap(),
            attachments.join("한글 #.PDF")
        );
        assert!(attachment_for_viewing(&document, "attachments/run.exe").is_err());
        assert!(attachment_for_viewing(&document, "attachments/missing.pdf").is_err());
        assert!(attachment_for_viewing(&document, "attachments/%2E%2E%5Coutside.pdf").is_err());
        fs::create_dir(attachments.join("folder.pdf")).unwrap();
        assert!(attachment_for_viewing(&document, "attachments/folder.pdf").is_err());
    }

    #[test]
    fn attachment_folder_must_be_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("note.md");
        let source = dir.path().join("source.txt");
        fs::write(&source, b"data").unwrap();
        fs::write(dir.path().join("attachments"), b"keep").unwrap();
        assert!(copy_attachment(&document, &source).is_err());
        assert_eq!(fs::read(dir.path().join("attachments")).unwrap(), b"keep");
    }
}
