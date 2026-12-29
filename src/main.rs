#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod files;
mod inline_editor;
mod selectable_text;

use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use iced::{
    Alignment, Color, Element, Font, Length, Subscription, Task, Theme, color, keyboard,
    widget::{
        button, column, container, image as iced_image, mouse_area, row, scrollable, space, text,
        text_input, tooltip,
    },
};
use iced_aw::{ContextMenu, menu, menu_bar};
use iced_fonts::codicon;
use pulldown_cmark::{Options, Parser, html};

const ACTIVITY_BAR_WIDTH: f32 = 54.0;
const SIDEBAR_MIN_WIDTH: f32 = 160.0;
const SIDEBAR_MAX_WIDTH: f32 = 600.0;
const SIDEBAR_RESIZE_HANDLE_WIDTH: f32 = 6.0;
const SIDEBAR_RESIZE_GRAB_OFFSET: f32 = SIDEBAR_RESIZE_HANDLE_WIDTH / 2.0;
const FONT_SCALE_MIN: f32 = 0.6;
const FONT_SCALE_MAX: f32 = 2.0;
const FONT_SCALE_STEP: f32 = 0.1;

#[derive(Debug, Clone)]
struct TreeEntry {
    path: PathBuf,
    directory: bool,
    depth: usize,
}

#[derive(Debug, Clone)]
enum Pending {
    PickFolder,
    CloseTab(PathBuf),
    Delete { path: PathBuf, directory: bool },
    Exit,
}

#[derive(Debug, Clone, Copy)]
enum InputKind {
    NewFile,
    NewFolder,
    Rename,
}

#[derive(Debug, Clone, Copy)]
enum ExplorerContextAction {
    Open,
    NewFile,
    NewFolder,
    Rename,
    Delete,
    Refresh,
}

#[derive(Debug, Clone)]
enum Dialog {
    Input {
        kind: InputKind,
        value: String,
    },
    Delete {
        path: PathBuf,
        directory: bool,
    },
    WikiLinkMatches(Vec<PathBuf>),
    Unsaved {
        pending: Pending,
        path: PathBuf,
        discarded: Vec<PathBuf>,
    },
}

#[derive(Debug, Clone)]
enum Message {
    Menu,
    PickFolder,
    OpenFile(PathBuf),
    SelectTab(PathBuf),
    SelectWikiLink(PathBuf),
    SelectExplorerEntry(PathBuf),
    ExplorerContextAction {
        path: PathBuf,
        action: ExplorerContextAction,
    },
    CloseTab(PathBuf),
    RenameEntry(PathBuf),
    HoverEntry(Option<PathBuf>),
    ToggleSidebar,
    ToggleSourceView,
    ToggleReadingMode,
    SelectionAutoScrollFrame,
    SelectRoot,
    ToggleFolder(PathBuf),
    NewFile,
    NewFolder,
    Rename,
    Delete,
    Refresh,
    Save,
    Print,
    Attach,
    Format(inline_editor::Format),
    Inline(PathBuf, inline_editor::Message),
    RenameInputChanged(String),
    SubmitInlineRename,
    CancelInlineRename,
    ClickAway,
    StartSidebarResize,
    SidebarPointerMoved(f32),
    EndSidebarResize,
    InputChanged(String),
    SubmitInput,
    ConfirmDelete,
    SaveAndContinue,
    DiscardAndContinue,
    CancelDialog,
    Keyboard(keyboard::Event),
    Close,
}

struct App {
    root: Option<PathBuf>,
    selected: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    tree: Vec<TreeEntry>,
    tabs: Vec<Document>,
    active: Option<usize>,
    dialog: Option<Dialog>,
    status: String,
    sidebar_visible: bool,
    image_preview: Option<(PathBuf, Result<iced::widget::image::Handle, String>)>,
    hovered_entry: Option<PathBuf>,
    inline_rename: Option<(PathBuf, String)>,
    sidebar_width: f32,
    sidebar_resizing: bool,
    reading_mode: bool,
    reading_selection: Option<String>,
    reading_selection_range: Option<(usize, usize)>,
    reading_selection_dragging: bool,
    reading_selection_auto_scroll_speed: f32,
    font_scale: f32,
    print_documents: Vec<tempfile::NamedTempFile>,
}

struct Document {
    path: PathBuf,
    content: inline_editor::InlineEditor,
    saved: String,
}

impl Document {
    fn new(path: PathBuf, contents: String) -> Self {
        let mut content = inline_editor::InlineEditor::new(&contents);
        content.set_document_path(path.clone());
        Self {
            path,
            content,
            saved: contents,
        }
    }

    fn dirty(&self) -> bool {
        self.content.markdown() != self.saved
    }
}

impl Default for App {
    fn default() -> Self {
        Self {
            root: None,
            selected: None,
            expanded: HashSet::new(),
            tree: Vec::new(),
            tabs: Vec::new(),
            active: None,
            dialog: None,
            status: "폴더를 열어 마크다운 문서를 편집하세요.".into(),
            sidebar_visible: true,
            image_preview: None,
            hovered_entry: None,
            inline_rename: None,
            sidebar_width: 260.0,
            sidebar_resizing: false,
            reading_mode: false,
            reading_selection: None,
            reading_selection_range: None,
            reading_selection_dragging: false,
            reading_selection_auto_scroll_speed: 0.0,
            font_scale: 1.0,
            print_documents: Vec::new(),
        }
    }
}

impl App {
    fn active_document(&self) -> Option<&Document> {
        self.active.and_then(|index| self.tabs.get(index))
    }

    fn clear_reading_selection(&mut self) {
        self.reading_selection = None;
        self.reading_selection_range = None;
        self.reading_selection_dragging = false;
        self.reading_selection_auto_scroll_speed = 0.0;
    }

    fn copy_reading_selection(&self) -> Option<Task<Message>> {
        if self.reading_mode {
            self.reading_selection.clone().map(iced::clipboard::write)
        } else {
            None
        }
    }

    fn adjust_font_scale(&mut self, delta: f32) {
        self.font_scale = (((self.font_scale + delta) / FONT_SCALE_STEP).round() * FONT_SCALE_STEP)
            .clamp(FONT_SCALE_MIN, FONT_SCALE_MAX);
    }

    fn finish_document_editing(document: &mut Document) {
        if document.content.is_source_view() {
            document.content.set_source_view(false);
        } else if document.content.is_editing() {
            let _ = document.content.update(inline_editor::Message::Finish);
        }
    }

    fn scan_tree(root: &Path, expanded: &HashSet<PathBuf>) -> std::io::Result<Vec<TreeEntry>> {
        fn visit(
            directory: &Path,
            depth: usize,
            expanded: &HashSet<PathBuf>,
            result: &mut Vec<TreeEntry>,
        ) -> std::io::Result<()> {
            for entry in files::entries(directory)? {
                let path = entry.path;
                let directory = entry.directory;
                result.push(TreeEntry {
                    path: path.clone(),
                    directory,
                    depth,
                });
                if directory && expanded.contains(&path) {
                    visit(&path, depth + 1, expanded, result)?;
                }
            }
            Ok(())
        }
        let mut result = Vec::new();
        visit(root, 0, expanded, &mut result)?;
        Ok(result)
    }

    fn refresh(&mut self) -> Result<(), String> {
        let Some(root) = &self.root else {
            return Err("먼저 폴더를 열어 주세요.".into());
        };
        self.tree = Self::scan_tree(root, &self.expanded)
            .map_err(|error| format!("파일 트리를 읽지 못했습니다: {error}"))?;
        Ok(())
    }

    fn refresh_after(&mut self, success: String) {
        self.status = match self.refresh() {
            Ok(()) => success,
            Err(error) => format!("{success} {error}"),
        };
    }

    fn parent_for_new(&self) -> Result<PathBuf, String> {
        let root = self.root.as_ref().ok_or("먼저 폴더를 열어 주세요.")?;
        let Some(selected) = &self.selected else {
            return Ok(root.clone());
        };
        if selected == root || self.tree.iter().any(|e| e.path == *selected && e.directory) {
            Ok(selected.clone())
        } else {
            selected
                .parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| "상위 폴더를 찾을 수 없습니다.".into())
        }
    }

    fn save(&mut self) -> bool {
        let Some(path) = self.active_document().map(|doc| doc.path.clone()) else {
            self.status = "저장할 문서가 없습니다.".into();
            return false;
        };
        self.save_document(&path)
    }

    fn save_document(&mut self, path: &Path) -> bool {
        let Some(document) = self.tabs.iter_mut().find(|doc| doc.path == path) else {
            self.status = format!("열린 문서를 찾을 수 없습니다: {}", path.display());
            return false;
        };
        let contents = document.content.markdown();
        match files::save(path, &document.saved, &contents) {
            Ok(()) => {
                document.saved = contents;
                self.status = format!("저장했습니다: {}", path.display());
                true
            }
            Err(error) => {
                self.status = format!("저장 실패: {error}");
                false
            }
        }
    }

    fn print_active_document(&mut self) {
        let Some((path, markdown)) = self
            .active_document()
            .map(|document| (document.path.clone(), document.content.markdown()))
        else {
            self.status = "인쇄할 문서를 먼저 열어 주세요.".into();
            return;
        };
        let html = match printable_html(&markdown, &path) {
            Ok(html) => html,
            Err(error) => {
                self.status = format!("인쇄 페이지를 만들지 못했습니다: {error}");
                return;
            }
        };
        let mut print_document = match tempfile::Builder::new()
            .prefix("markdown-studio-print-")
            .suffix(".html")
            .tempfile()
        {
            Ok(file) => file,
            Err(error) => {
                self.status = format!("인쇄 임시 파일을 만들지 못했습니다: {error}");
                return;
            }
        };
        if let Err(error) = print_document.write_all(html.as_bytes()) {
            self.status = format!("인쇄 페이지를 저장하지 못했습니다: {error}");
            return;
        }
        if let Err(error) = open::that_detached(print_document.path()) {
            self.status = format!("인쇄 페이지를 열지 못했습니다: {error}");
            return;
        }
        self.print_documents.push(print_document);
        self.status = "기본 브라우저에서 인쇄 대화상자를 열었습니다.".into();
    }

    fn finish_inline_rename(&mut self) -> Result<(), String> {
        let Some((path, value)) = self.inline_rename.clone() else {
            return Ok(());
        };
        self.selected = Some(path);
        self.submit_input(InputKind::Rename, &value)?;
        self.inline_rename = None;
        Ok(())
    }

    fn request(&mut self, pending: Pending) -> Task<Message> {
        self.continue_request(pending, Vec::new())
    }

    fn continue_request(&mut self, pending: Pending, discarded: Vec<PathBuf>) -> Task<Message> {
        let affected = self.tabs.iter().find(|doc| {
            let affects = match &pending {
                Pending::PickFolder | Pending::Exit => true,
                Pending::CloseTab(path) => doc.path == *path,
                Pending::Delete { path, .. } => doc.path.starts_with(path),
            };
            affects && doc.dirty() && !discarded.contains(&doc.path)
        });
        if let Some(doc) = affected {
            self.dialog = Some(Dialog::Unsaved {
                pending,
                path: doc.path.clone(),
                discarded,
            });
            return Task::none();
        }
        self.dialog = None;
        self.perform(pending)
    }

    fn select_tab(&mut self, path: &Path) {
        if let Some(index) = self.tabs.iter().position(|doc| doc.path == path) {
            self.active = Some(index);
            self.selected = Some(path.to_path_buf());
            self.image_preview = None;
            self.clear_reading_selection();
        } else {
            self.status = format!("열린 문서를 찾을 수 없습니다: {}", path.display());
        }
    }

    fn open_file(&mut self, path: PathBuf) {
        self.clear_reading_selection();
        if !files::markdown(&path) {
            self.selected = Some(path.clone());
            if files::is_preview_image(&path) {
                let preview = inline_editor::load_image_preview(&path);
                self.status = match &preview {
                    Ok(_) => format!("이미지를 열었습니다: {}", path.display()),
                    Err(error) => format!("이미지 미리보기 실패: {error}"),
                };
                self.image_preview = Some((path, preview));
            } else {
                self.image_preview = None;
                self.status = match files::attachment_file_for_viewing(&path)
                    .and_then(|file| open::that_detached(&file).map(|()| file))
                {
                    Ok(file) => format!("기본 앱에 열기를 요청했습니다: {}", file.display()),
                    Err(error) => format!("첨부 파일 열기 실패: {error}"),
                };
            }
            return;
        }
        self.image_preview = None;
        if self.tabs.iter().any(|doc| doc.path == path) {
            self.select_tab(&path);
            return;
        }
        match fs::read_to_string(&path) {
            Ok(contents) => {
                self.tabs.push(Document::new(path.clone(), contents));
                self.active = Some(self.tabs.len() - 1);
                self.selected = Some(path.clone());
                self.status = format!("문서를 열었습니다: {}", path.display());
            }
            Err(error) => self.status = format!("문서 열기 실패: {error}"),
        }
    }

    fn remove_tab(&mut self, index: usize) {
        let removes_active = self.active == Some(index);
        let removed = self.tabs.remove(index);
        self.active = match self.active {
            Some(active) if active == index => {
                if self.tabs.is_empty() {
                    None
                } else {
                    Some(index.min(self.tabs.len() - 1))
                }
            }
            Some(active) if active > index => Some(active - 1),
            active => active,
        };
        if self.selected.as_ref() == Some(&removed.path) {
            self.selected = self.active_document().map(|doc| doc.path.clone());
        }
        if removes_active {
            self.clear_reading_selection();
        }
    }

    fn perform(&mut self, pending: Pending) -> Task<Message> {
        match pending {
            Pending::PickFolder => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("작업 폴더 열기")
                    .pick_folder()
                {
                    match fs::canonicalize(&path).and_then(|root| {
                        Self::scan_tree(&root, &HashSet::new()).map(|tree| (root, tree))
                    }) {
                        Ok((root, tree)) => {
                            self.selected = Some(root.clone());
                            self.root = Some(root.clone());
                            self.expanded.clear();
                            self.tree = tree;
                            self.tabs.clear();
                            self.active = None;
                            self.clear_reading_selection();
                            self.image_preview = None;
                            self.status = format!("폴더를 열었습니다: {}", root.display());
                        }
                        Err(error) => self.status = format!("폴더 열기 실패: {error}"),
                    }
                }
            }
            Pending::CloseTab(path) => {
                if let Some(index) = self.tabs.iter().position(|doc| doc.path == path) {
                    self.remove_tab(index);
                }
            }
            Pending::Delete { path, directory } => match files::remove(&path, directory) {
                Ok(()) => {
                    for index in (0..self.tabs.len()).rev() {
                        if self.tabs[index].path.starts_with(&path) {
                            self.remove_tab(index);
                        }
                    }
                    self.expanded.retain(|entry| !entry.starts_with(&path));
                    self.selected = path.parent().map(Path::to_path_buf);
                    self.refresh_after(format!("삭제했습니다: {}", path.display()));
                }
                Err(error) => {
                    self.status = format!("삭제 실패 (폴더는 비어 있어야 합니다): {error}");
                }
            },
            Pending::Exit => return iced::exit(),
        }
        Task::none()
    }

    fn submit_input(&mut self, kind: InputKind, value: &str) -> Result<(), String> {
        match kind {
            InputKind::NewFile | InputKind::NewFolder => {
                let parent = self.parent_for_new()?;
                let name = match kind {
                    InputKind::NewFile => files::file_name(value)?,
                    InputKind::NewFolder => {
                        files::validate_name(value)?;
                        value.to_owned()
                    }
                    InputKind::Rename => unreachable!(),
                };
                let path = parent.join(name);
                match kind {
                    InputKind::NewFile => files::create_file(&path),
                    InputKind::NewFolder => fs::create_dir(&path),
                    InputKind::Rename => unreachable!(),
                }
                .map_err(|error| format!("생성 실패: {error}"))?;
                if self.root.as_ref() != Some(&parent) {
                    self.expanded.insert(parent);
                }
                if matches!(kind, InputKind::NewFile) {
                    self.tabs.push(Document::new(path.clone(), String::new()));
                    self.active = Some(self.tabs.len() - 1);
                    self.clear_reading_selection();
                }
                self.selected = Some(path.clone());
                self.refresh_after(format!("생성했습니다: {}", path.display()));
            }
            InputKind::Rename => {
                let source = self.selected.clone().ok_or("항목을 선택해 주세요.")?;
                if self.root.as_ref() == Some(&source) {
                    return Err("작업 폴더 자체의 이름은 변경할 수 없습니다.".into());
                }
                let entry = self
                    .tree
                    .iter()
                    .find(|entry| entry.path == source)
                    .ok_or("선택한 항목이 트리에 없습니다. 새로고침해 주세요.")?;
                let name = if entry.directory {
                    files::validate_name(value)?;
                    value.to_owned()
                } else {
                    files::file_name(value)?
                };
                let destination = source.parent().ok_or("상위 폴더가 없습니다.")?.join(name);
                files::rename(&source, &destination)
                    .map_err(|error| format!("이름 변경 실패: {error}"))?;
                for doc in &mut self.tabs {
                    if let Ok(suffix) = doc.path.strip_prefix(&source) {
                        doc.path = destination.join(suffix);
                        doc.content.set_document_path(doc.path.clone());
                    }
                }
                self.expanded = self
                    .expanded
                    .iter()
                    .map(|path| match path.strip_prefix(&source) {
                        Ok(suffix) => destination.join(suffix),
                        Err(_) => path.clone(),
                    })
                    .collect();
                self.selected = Some(destination.clone());
                self.refresh_after(format!("이름을 변경했습니다: {}", destination.display()));
            }
        }
        Ok(())
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        if self.inline_rename.is_some()
            && !matches!(
                &message,
                Message::RenameInputChanged(_)
                    | Message::SubmitInlineRename
                    | Message::CancelInlineRename
                    | Message::Keyboard(_)
                    | Message::HoverEntry(_)
                    | Message::SidebarPointerMoved(_)
                    | Message::EndSidebarResize
            )
        {
            if let Err(error) = self.finish_inline_rename() {
                self.status = error;
                return Task::none();
            }
        }
        if self.dialog.is_some()
            && !matches!(
                message,
                Message::InputChanged(_)
                    | Message::SubmitInput
                    | Message::ConfirmDelete
                    | Message::SaveAndContinue
                    | Message::DiscardAndContinue
                    | Message::CancelDialog
                    | Message::SelectWikiLink(_)
                    | Message::Close
            )
        {
            return Task::none();
        }
        match message {
            Message::Menu => {}
            Message::PickFolder => return self.request(Pending::PickFolder),
            Message::OpenFile(path) => self.open_file(path),
            Message::SelectTab(path) => self.select_tab(&path),
            Message::SelectWikiLink(path) => {
                if matches!(
                    &self.dialog,
                    Some(Dialog::WikiLinkMatches(paths)) if paths.contains(&path)
                ) {
                    self.dialog = None;
                    self.open_file(path);
                } else {
                    self.status = "위키 링크 목록에서 페이지를 선택해 주세요.".into();
                }
            }
            Message::SelectExplorerEntry(path) => {
                if self.root.as_ref() == Some(&path)
                    || self.tree.iter().any(|entry| entry.path == path)
                {
                    self.selected = Some(path);
                }
            }
            Message::ExplorerContextAction { path, action } => {
                let is_root = self.root.as_ref() == Some(&path);
                let is_directory = is_root
                    || self
                        .tree
                        .iter()
                        .any(|entry| entry.path == path && entry.directory);
                if !is_root && !self.tree.iter().any(|entry| entry.path == path) {
                    self.status = "탐색기에서 항목을 찾을 수 없습니다.".into();
                    return Task::none();
                }
                self.selected = Some(path.clone());
                match action {
                    ExplorerContextAction::Open if is_directory => {
                        return self.update(Message::ToggleFolder(path));
                    }
                    ExplorerContextAction::Open if !is_root => {
                        return self.update(Message::OpenFile(path));
                    }
                    ExplorerContextAction::Open => {
                        self.status = "작업 폴더는 파일처럼 열 수 없습니다.".into();
                    }
                    ExplorerContextAction::NewFile => return self.update(Message::NewFile),
                    ExplorerContextAction::NewFolder => return self.update(Message::NewFolder),
                    ExplorerContextAction::Rename => return self.update(Message::Rename),
                    ExplorerContextAction::Delete => return self.update(Message::Delete),
                    ExplorerContextAction::Refresh => return self.update(Message::Refresh),
                }
            }
            Message::CloseTab(path) => return self.request(Pending::CloseTab(path)),
            Message::RenameEntry(path) => {
                if self.tree.iter().any(|entry| entry.path == path) {
                    let value = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    self.selected = Some(path.clone());
                    self.inline_rename = Some((path, value));
                    return iced::widget::operation::focus("tree-rename-input");
                } else {
                    self.status = "이름을 변경할 항목이 트리에 없습니다.".into();
                }
            }
            Message::HoverEntry(path) => self.hovered_entry = path,
            Message::ToggleSidebar => {
                self.sidebar_visible = !self.sidebar_visible;
                self.sidebar_resizing = false;
            }
            Message::StartSidebarResize => {
                self.sidebar_resizing = true;
            }
            Message::SidebarPointerMoved(x) => {
                if self.sidebar_resizing {
                    self.sidebar_width = (x - ACTIVITY_BAR_WIDTH - SIDEBAR_RESIZE_GRAB_OFFSET)
                        .clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
                }
            }
            Message::EndSidebarResize => self.sidebar_resizing = false,
            Message::ToggleSourceView => {
                if let Some(index) = self.active
                    && !self.reading_mode
                {
                    let source_view = !self.tabs[index].content.is_source_view();
                    self.tabs[index].content.set_source_view(source_view);
                }
            }
            Message::ToggleReadingMode => {
                if self.active.is_some() {
                    self.clear_reading_selection();
                    if self.reading_mode {
                        self.reading_mode = false;
                    } else {
                        for document in &mut self.tabs {
                            Self::finish_document_editing(document);
                        }
                        self.reading_mode = true;
                    }
                }
            }
            Message::SelectionAutoScrollFrame => {
                if self.reading_mode
                    && self.reading_selection_dragging
                    && self.reading_selection_auto_scroll_speed != 0.0
                {
                    return iced::widget::operation::scroll_by(
                        "reading-document-scroll",
                        iced::widget::operation::AbsoluteOffset {
                            x: 0.0,
                            y: self.reading_selection_auto_scroll_speed,
                        },
                    );
                }
            }
            Message::SelectRoot => self.selected = self.root.clone(),
            Message::NewFile => {
                if let Err(error) = self.parent_for_new() {
                    self.status = error;
                } else {
                    self.dialog = Some(Dialog::Input {
                        kind: InputKind::NewFile,
                        value: String::new(),
                    });
                }
            }
            Message::Close => {
                self.inline_rename = None;
                return self.request(Pending::Exit);
            }
            Message::ToggleFolder(path) => {
                self.selected = Some(path.clone());
                if !self.expanded.remove(&path) {
                    self.expanded.insert(path);
                }
                if let Err(error) = self.refresh() {
                    self.status = error;
                }
            }
            Message::NewFolder => {
                if let Err(error) = self.parent_for_new() {
                    self.status = error;
                } else {
                    self.dialog = Some(Dialog::Input {
                        kind: InputKind::NewFolder,
                        value: String::new(),
                    });
                }
            }
            Message::Rename | Message::Delete => {
                let selected = self.selected.clone();
                let entry = selected
                    .as_ref()
                    .and_then(|path| self.tree.iter().find(|entry| &entry.path == path));
                if let Some(entry) = entry {
                    if matches!(message, Message::Rename) {
                        self.dialog = Some(Dialog::Input {
                            kind: InputKind::Rename,
                            value: entry
                                .path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        });
                    } else {
                        self.dialog = Some(Dialog::Delete {
                            path: entry.path.clone(),
                            directory: entry.directory,
                        });
                    }
                } else {
                    self.status = "트리에서 파일이나 폴더를 선택해 주세요. 작업 폴더 자체는 변경할 수 없습니다.".into();
                }
            }
            Message::Refresh => {
                self.status = match self.refresh() {
                    Ok(()) => "파일 트리를 새로고침했습니다.".into(),
                    Err(error) => error,
                }
            }
            Message::Save => {
                self.save();
            }
            Message::Print => self.print_active_document(),
            Message::Attach => {
                if let Some(index) = self.active {
                    if self.reading_mode {
                        return Task::none();
                    }
                    if !self.tabs[index].content.can_append_attachment() {
                        self.status = "문서 끝의 마크다운 블록이 닫히지 않아 첨부할 수 없습니다. 편집을 완료한 뒤 다시 시도해 주세요.".into();
                        return Task::none();
                    }
                    if let Some(source) = rfd::FileDialog::new()
                        .set_title("문서에 첨부할 파일 선택")
                        .pick_file()
                    {
                        let attachments = self.tabs[index]
                            .path
                            .parent()
                            .map(|parent| parent.join("attachments"));
                        match files::copy_attachment(&self.tabs[index].path, &source) {
                            Ok(markdown) => {
                                if let (Some(mut directory), Some(root)) =
                                    (attachments, self.root.clone())
                                {
                                    while directory.starts_with(&root) && directory != root {
                                        self.expanded.insert(directory.clone());
                                        let Some(parent) = directory.parent() else {
                                            break;
                                        };
                                        directory = parent.to_path_buf();
                                    }
                                }
                                match self.tabs[index].content.append_attachment(&markdown) {
                                    Ok(()) => self.refresh_after("첨부했습니다. 문서를 저장해 주세요. 첨부 파일은 변경을 버려도 남습니다.".into()),
                                    Err(error) => self.refresh_after(format!("{error} 복사한 첨부 파일은 attachments 폴더에 남아 있습니다.")),
                                }
                            }
                            Err(error) => self.status = format!("첨부 실패: {error}"),
                        }
                    }
                } else {
                    self.status = "첨부할 문서를 먼저 열어 주세요.".into();
                }
            }
            Message::Format(format) => {
                if let Some(index) = self.active {
                    if self.reading_mode {
                        return Task::none();
                    }
                    let path = self.tabs[index].path.clone();
                    match self.tabs[index].content.format(format) {
                        Ok(task) => {
                            return task.map(move |message| Message::Inline(path.clone(), message));
                        }
                        Err(error) => self.status = error.into(),
                    }
                } else {
                    self.status = "먼저 문서를 열고 편집할 블록을 선택해 주세요.".into();
                }
            }
            Message::Inline(path, action) => {
                if let Some(index) = self.active
                    && self.tabs[index].path == path
                {
                    if self.reading_mode
                        && !matches!(
                            &action,
                            inline_editor::Message::OpenWikiLink(_)
                                | inline_editor::Message::OpenAttachment(_)
                                | inline_editor::Message::OpenUrl(_)
                                | inline_editor::Message::SaveAttachment(_)
                                | inline_editor::Message::TextSelection(_)
                                | inline_editor::Message::CopySelection
                        )
                    {
                        return Task::none();
                    }
                    if matches!(&action, inline_editor::Message::CopySelection) {
                        return self.copy_reading_selection().unwrap_or_else(Task::none);
                    }
                    if let inline_editor::Message::TextSelection(selection) = &action {
                        if !self.reading_mode {
                            return Task::none();
                        }
                        match selection {
                            selectable_text::SelectionEvent::Started(anchor) => {
                                self.reading_selection = None;
                                self.reading_selection_range = Some((*anchor, *anchor));
                                self.reading_selection_dragging = true;
                                self.reading_selection_auto_scroll_speed = 0.0;
                            }
                            selectable_text::SelectionEvent::Changed {
                                anchor,
                                extent,
                                text,
                            } => {
                                self.reading_selection_range = Some((*anchor, *extent));
                                self.reading_selection = (!text.is_empty()).then(|| text.clone());
                            }
                            selectable_text::SelectionEvent::Ended => {
                                self.reading_selection_dragging = false;
                                self.reading_selection_auto_scroll_speed = 0.0;
                            }
                            selectable_text::SelectionEvent::AutoScroll(speed) => {
                                self.reading_selection_auto_scroll_speed = *speed;
                            }
                        }
                        return Task::none();
                    }
                    if let inline_editor::Message::OpenWikiLink(target) = &action {
                        let search_root = self.root.as_deref().or_else(|| path.parent());
                        let result = search_root
                            .ok_or_else(|| {
                                std::io::Error::new(
                                    std::io::ErrorKind::InvalidInput,
                                    "작업 폴더를 확인할 수 없습니다.",
                                )
                            })
                            .and_then(|root| files::find_wikilink_matches(&path, root, target));
                        match result {
                            Ok(mut matches) => match matches.len() {
                                0 => {
                                    self.status =
                                        format!("위키 링크 페이지를 찾지 못했습니다: {target}");
                                }
                                1 => self.open_file(matches.remove(0)),
                                _ => self.dialog = Some(Dialog::WikiLinkMatches(matches)),
                            },
                            Err(error) => {
                                self.status = format!("위키 링크를 열지 못했습니다: {error}");
                            }
                        }
                        return Task::none();
                    }
                    if let inline_editor::Message::OpenUrl(target) = &action {
                        if !self.reading_mode {
                            return Task::none();
                        }
                        self.status = match parse_browser_url(target) {
                            Ok(url) => match open::that_detached(url.as_str()) {
                                Ok(()) => format!("브라우저에서 열기를 요청했습니다: {url}"),
                                Err(error) => format!("URL 열기 실패: {error}"),
                            },
                            Err(error) => format!("URL 열기 실패: {error}"),
                        };
                        return Task::none();
                    }
                    if let inline_editor::Message::OpenAttachment(destination) = &action {
                        self.status = match files::attachment_for_viewing(&path, destination)
                            .and_then(|attachment| {
                                open::that_detached(&attachment).map(|()| attachment)
                            }) {
                            Ok(attachment) => {
                                format!("기본 앱에 열기를 요청했습니다: {}", attachment.display())
                            }
                            Err(error) => format!("첨부 파일 열기 실패: {error}"),
                        };
                        return Task::none();
                    }
                    if let inline_editor::Message::SaveAttachment(destination) = action {
                        match files::attachment_path(&path, &destination) {
                            Ok(source) => {
                                let name = source.file_name().unwrap_or_default().to_string_lossy();
                                if let Some(target) = rfd::FileDialog::new()
                                    .set_title("첨부 파일을 다른 이름으로 저장")
                                    .set_file_name(name.as_ref())
                                    .save_file()
                                {
                                    self.status = match files::save_attachment(
                                        &path,
                                        &destination,
                                        &target,
                                    ) {
                                        Ok(()) => format!(
                                            "첨부 파일을 저장했습니다: {}",
                                            target.display()
                                        ),
                                        Err(error) => format!(
                                            "첨부 파일 저장 실패 (기존 파일은 덮어쓰지 않습니다): {error}"
                                        ),
                                    };
                                }
                            }
                            Err(error) => self.status = format!("첨부 파일 저장 실패: {error}"),
                        }
                        return Task::none();
                    }
                    return self.tabs[index]
                        .content
                        .update(action)
                        .map(move |message| Message::Inline(path.clone(), message));
                }
            }
            Message::InputChanged(value) => {
                if let Some(Dialog::Input { value: current, .. }) = &mut self.dialog {
                    *current = value;
                }
            }
            Message::RenameInputChanged(value) => {
                if let Some((_, current)) = &mut self.inline_rename {
                    *current = value;
                }
            }
            Message::SubmitInlineRename => {
                if let Err(error) = self.finish_inline_rename() {
                    self.status = error;
                }
            }
            Message::CancelInlineRename => self.inline_rename = None,
            Message::ClickAway => {}
            Message::SubmitInput => {
                if let Some(Dialog::Input { kind, value }) = self.dialog.clone() {
                    match self.submit_input(kind, &value) {
                        Ok(()) => self.dialog = None,
                        Err(error) => self.status = error,
                    }
                }
            }
            Message::ConfirmDelete => {
                if let Some(Dialog::Delete { path, directory }) = self.dialog.take() {
                    return self.request(Pending::Delete { path, directory });
                }
            }
            Message::SaveAndContinue => {
                if let Some(Dialog::Unsaved {
                    pending,
                    path,
                    discarded,
                }) = self.dialog.clone()
                    && self.save_document(&path)
                {
                    self.dialog = None;
                    return self.continue_request(pending, discarded);
                }
            }
            Message::DiscardAndContinue => {
                if let Some(Dialog::Unsaved {
                    pending,
                    path,
                    mut discarded,
                }) = self.dialog.take()
                {
                    discarded.push(path);
                    return self.continue_request(pending, discarded);
                }
            }
            Message::CancelDialog => self.dialog = None,
            Message::Keyboard(keyboard::Event::KeyPressed {
                key,
                modified_key,
                modifiers,
                ..
            }) => {
                if self.inline_rename.is_some() {
                    if matches!(
                        key.as_ref(),
                        keyboard::Key::Named(keyboard::key::Named::Escape)
                    ) {
                        return self.update(Message::CancelInlineRename);
                    }
                    return Task::none();
                }
                if matches!(
                    key.as_ref(),
                    keyboard::Key::Named(keyboard::key::Named::Escape)
                ) && let Some(index) = self.active
                    && self.tabs[index].content.is_editing()
                {
                    let path = self.tabs[index].path.clone();
                    return self.update(Message::Inline(path, inline_editor::Message::Finish));
                }
                if modifiers.command() {
                    if let Some(delta) = font_scale_delta(key.as_ref(), modified_key.as_ref()) {
                        self.adjust_font_scale(delta);
                        return Task::none();
                    }
                    match key.as_ref() {
                        keyboard::Key::Character("c" | "C") if self.reading_mode => {
                            if let Some(task) = self.copy_reading_selection() {
                                return task;
                            }
                        }
                        keyboard::Key::Character("s" | "S") => {
                            self.save();
                        }
                        keyboard::Key::Character("n" | "N") => {
                            return self.update(Message::NewFile);
                        }
                        keyboard::Key::Character("p" | "P") => {
                            return self.update(Message::Print);
                        }
                        _ => {}
                    }
                }
            }
            Message::Keyboard(_) => {}
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let sidebar_resize = if self.sidebar_resizing {
            iced::event::listen_with(sidebar_resize_event)
        } else {
            Subscription::none()
        };
        let selection_auto_scroll = if self.reading_mode
            && self.reading_selection_dragging
            && self.reading_selection_auto_scroll_speed != 0.0
        {
            iced::window::frames().map(|_| Message::SelectionAutoScrollFrame)
        } else {
            Subscription::none()
        };
        Subscription::batch([
            keyboard::listen().map(Message::Keyboard),
            sidebar_resize,
            selection_auto_scroll,
            iced::window::close_requests().map(|_| Message::Close),
        ])
    }

    fn view(&self) -> Element<'_, Message> {
        let file_menu = menu!(
            (menu_button("폴더 열기", Message::PickFolder)),
            (menu_button("새 마크다운 파일  Ctrl+N", Message::NewFile)),
            (menu_button("이미지 또는 파일 첨부", Message::Attach)),
            (menu_button("저장  Ctrl+S", Message::Save)),
            (menu_button("인쇄  Ctrl+P", Message::Print)),
            (menu_button("종료", Message::Close))
        )
        .width(240.0);
        let tree_menu = menu!(
            (menu_button("새 폴더", Message::NewFolder)),
            (menu_button("이름 변경", Message::Rename)),
            (menu_button("삭제", Message::Delete)),
            (menu_button("새로고침", Message::Refresh))
        )
        .width(200.0);
        let bar = menu_bar!(
            (chrome_button("파일", Message::Menu, false), file_menu),
            (chrome_button("트리", Message::Menu, false), tree_menu)
        );

        let title_bar = container(
            row![
                text("M").size(20).color(color!(0x4fc1ff)),
                bar,
                space::horizontal(),
            ]
            .align_y(Alignment::Center)
            .spacing(12),
        )
        .padding([3, 12])
        .width(Length::Fill)
        .style(|_| container::background(color!(0x323233)));

        let activity_bar = container(
            column![icon_button(
                codicon::files(),
                "탐색기 표시/숨기기",
                Message::ToggleSidebar,
                self.sidebar_visible,
            )]
            .width(ACTIVITY_BAR_WIDTH)
            .padding([10, 8])
            .height(Length::Fill),
        )
        .height(Length::Fill)
        .style(|_| container::background(color!(0x333333)));

        let mut items = column![].width(Length::Fill);
        if let Some(root) = &self.root {
            let label = root
                .file_name()
                .unwrap_or(root.as_os_str())
                .to_string_lossy();
            let selected = self.selected.as_ref() == Some(root);
            let root_button = button(
                row![
                    codicon::chevron_down().size(14),
                    codicon::folder_opened().size(16).color(color!(0xdcb67a)),
                    text(label).size(13),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .on_press(Message::SelectRoot)
            .width(Length::Fill)
            .padding([6, 10])
            .style(move |_, status| chrome_button_style(status, selected));
            let root_area = mouse_area(root_button).on_right_press(Message::SelectRoot);
            items = items.push(explorer_context_menu(
                root_area,
                root.clone(),
                vec![
                    ("새 파일", ExplorerContextAction::NewFile),
                    ("새 폴더", ExplorerContextAction::NewFolder),
                    ("새로고침", ExplorerContextAction::Refresh),
                ],
            ));
            for entry in &self.tree {
                let name = entry.path.file_name().unwrap_or_default().to_string_lossy();
                let label: Element<'_, Message> = match &self.inline_rename {
                    Some((path, value)) if path == &entry.path => text_input("", value)
                        .id("tree-rename-input")
                        .on_input(Message::RenameInputChanged)
                        .on_submit(Message::SubmitInlineRename)
                        .size(13)
                        .padding([2, 4])
                        .width(Length::Fill)
                        .into(),
                    _ => text(name).size(13).into(),
                };
                let expanded = self.expanded.contains(&entry.path);
                let chevron: Element<'_, Message> = if entry.directory {
                    if expanded {
                        codicon::chevron_down().size(14).into()
                    } else {
                        codicon::chevron_right().size(14).into()
                    }
                } else {
                    space::horizontal().width(14).into()
                };
                let icon = if entry.directory {
                    if expanded {
                        codicon::folder_opened().color(color!(0xdcb67a))
                    } else {
                        codicon::folder().color(color!(0xdcb67a))
                    }
                } else if files::markdown(&entry.path) {
                    codicon::markdown().color(color!(0x4fc1ff))
                } else {
                    codicon::file_media().color(color!(0xcccccc))
                };
                let message = if entry.directory {
                    Message::ToggleFolder(entry.path.clone())
                } else {
                    Message::OpenFile(entry.path.clone())
                };
                let selected = self.selected.as_ref() == Some(&entry.path);
                let hovered = self.hovered_entry.as_ref() == Some(&entry.path);
                let entry_area = mouse_area(
                    container(
                        row![
                            space::horizontal().width(14.0 * (entry.depth + 1) as f32),
                            chevron,
                            icon.size(16),
                            label,
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([4, 10])
                    .style(move |_| container::Style {
                        background: if hovered {
                            Some(color!(0x454545).into())
                        } else if selected {
                            Some(color!(0x37373d).into())
                        } else {
                            None
                        },
                        text_color: Some(color!(0xcccccc)),
                        ..container::Style::default()
                    }),
                )
                .on_press(message)
                .on_double_click(Message::RenameEntry(entry.path.clone()))
                .on_right_press(Message::SelectExplorerEntry(entry.path.clone()))
                .on_enter(Message::HoverEntry(Some(entry.path.clone())))
                .on_exit(Message::HoverEntry(None))
                .interaction(iced::mouse::Interaction::Pointer);
                let actions = if entry.directory {
                    vec![
                        ("펼치기/접기", ExplorerContextAction::Open),
                        ("새 파일", ExplorerContextAction::NewFile),
                        ("새 폴더", ExplorerContextAction::NewFolder),
                        ("이름 변경", ExplorerContextAction::Rename),
                        ("삭제", ExplorerContextAction::Delete),
                        ("새로고침", ExplorerContextAction::Refresh),
                    ]
                } else {
                    vec![
                        ("열기", ExplorerContextAction::Open),
                        ("새 파일", ExplorerContextAction::NewFile),
                        ("새 폴더", ExplorerContextAction::NewFolder),
                        ("이름 변경", ExplorerContextAction::Rename),
                        ("삭제", ExplorerContextAction::Delete),
                        ("새로고침", ExplorerContextAction::Refresh),
                    ]
                };
                items = items.push(explorer_context_menu(
                    entry_area,
                    entry.path.clone(),
                    actions,
                ));
            }
        } else {
            items = items.push(
                column![
                    text("열린 폴더가 없습니다.").size(13),
                    chrome_button("폴더 열기", Message::PickFolder, true)
                ]
                .spacing(10)
                .padding(12),
            );
        }
        let sidebar = container(column![
            row![
                icon_button(codicon::new_file(), "새 파일", Message::NewFile, false),
                icon_button(codicon::new_folder(), "새 폴더", Message::NewFolder, false),
                icon_button(codicon::refresh(), "새로고침", Message::Refresh, false),
                icon_button(codicon::edit(), "이름 변경", Message::Rename, false),
                icon_button(codicon::trash(), "삭제", Message::Delete, false),
                icon_button(
                    codicon::folder_opened(),
                    "폴더 열기",
                    Message::PickFolder,
                    false
                ),
            ]
            .spacing(2)
            .padding([8, 6]),
            scrollable(items).height(Length::Fill),
        ])
        .width(self.sidebar_width)
        .height(Length::Fill)
        .style(|_| container::background(color!(0x252526)));

        let mut tabs = row![].align_y(Alignment::Center);
        for (index, doc) in self.tabs.iter().enumerate() {
            let name = doc
                .path
                .file_name()
                .unwrap_or(doc.path.as_os_str())
                .to_string_lossy();
            let selected = self.active == Some(index);
            let path = doc.path.clone();
            let label = button(
                row![
                    codicon::markdown().size(16).color(color!(0x4fc1ff)),
                    container(text(name).size(13).wrapping(text::Wrapping::None))
                        .width(Length::Fill)
                        .height(20)
                        .clip(true),
                    container(text(if doc.dirty() { "●" } else { "" }).size(12)).width(14),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([4, 10])
            .width(Length::Fill)
            .on_press(Message::SelectTab(path.clone()))
            .style(move |_, status| chrome_button_style(status, selected));
            let tab = column![
                container(space::vertical().height(2))
                    .width(Length::Fill)
                    .style(move |_| {
                        container::background(if selected {
                            color!(0x007acc)
                        } else {
                            Color::TRANSPARENT
                        })
                    }),
                container(
                    row![
                        tooltip(
                            label,
                            text(doc.path.display().to_string()).size(12),
                            tooltip::Position::Bottom,
                        )
                        .gap(4)
                        .style(container::rounded_box),
                        tooltip(
                            button(codicon::close().size(16))
                                .on_press(Message::CloseTab(path))
                                .padding([4, 9])
                                .style(|_, status| chrome_button_style(status, false)),
                            text("탭 닫기").size(12),
                            tooltip::Position::Bottom,
                        )
                        .gap(4)
                        .style(container::rounded_box),
                    ]
                    .align_y(Alignment::Center)
                    .width(Length::Fill)
                )
                .width(Length::Fill)
                .style(move |_| container::background(if selected {
                    color!(0x1e1e1e)
                } else {
                    color!(0x2d2d2d)
                }))
            ]
            .width(200);
            tabs = tabs.push(tab);
        }
        if self.tabs.is_empty() {
            tabs = tabs.push(
                container(text("시작").size(13))
                    .padding([6, 14])
                    .style(|_| container::background(color!(0x1e1e1e))),
            );
        }
        let reading_mode = self.reading_mode;
        let mut controls = row![].align_y(Alignment::Center);
        if !reading_mode {
            controls = controls.push(icon_button(codicon::link(), "첨부", Message::Attach, false));
            let source_view = self
                .active_document()
                .is_some_and(|doc| doc.content.is_source_view());
            controls = controls.push(icon_button_maybe(
                if source_view {
                    codicon::preview()
                } else {
                    codicon::markdown()
                },
                if source_view {
                    "미리보기"
                } else {
                    "원문 보기"
                },
                self.active_document()
                    .is_some()
                    .then_some(Message::ToggleSourceView),
                source_view,
            ));
        }
        controls = controls.push(icon_button_maybe(
            if reading_mode {
                codicon::edit()
            } else {
                codicon::eye()
            },
            if reading_mode {
                "편집 모드"
            } else {
                "읽기 모드"
            },
            self.active_document()
                .is_some()
                .then_some(Message::ToggleReadingMode),
            reading_mode,
        ));
        controls = controls.push(icon_button(
            codicon::file_pdf(),
            "인쇄",
            Message::Print,
            false,
        ));
        controls = controls.push(icon_button(codicon::save(), "저장", Message::Save, false));
        let tab_bar = container(
            row![
                scrollable(tabs)
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::default(),
                    ))
                    .width(Length::Fill),
                controls,
            ]
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .style(|_| container::background(color!(0x252526)));

        let breadcrumb = self
            .image_preview
            .as_ref()
            .map(|(path, _)| path.display().to_string())
            .or_else(|| {
                self.active_document().map(|doc| {
                    self.root
                        .as_ref()
                        .and_then(|root| doc.path.strip_prefix(root).ok())
                        .unwrap_or(&doc.path)
                        .display()
                        .to_string()
                })
            })
            .unwrap_or_else(|| "시작".into());
        let editor: Element<'_, Message> = if let Some((_, preview)) = &self.image_preview {
            match preview {
                Ok(handle) => container(
                    iced_image(handle.clone())
                        .width(Length::Fill)
                        .height(Length::Fill),
                )
                .padding(16)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
                Err(error) => container(
                    text(format!("이미지 미리보기에 실패했습니다: {error}"))
                        .size(14)
                        .color(color!(0xf48771)),
                )
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            }
        } else if let Some(doc) = self.active_document() {
            doc.content
                .view(
                    reading_mode,
                    self.reading_selection.is_some(),
                    self.reading_selection_range,
                    self.reading_selection_dragging,
                    self.reading_selection_auto_scroll_speed,
                    self.font_scale,
                )
                .map(move |message| Message::Inline(doc.path.clone(), message))
        } else {
            container(
                column![
                    text("Markdown Studio").size(28).color(color!(0xcccccc)),
                    text("마크다운 문서를 열어 편집을 시작하세요.")
                        .size(15)
                        .color(color!(0x999999)),
                    chrome_button("폴더 열기", Message::PickFolder, true),
                    text("새 문서  Ctrl+N    ·    저장  Ctrl+S")
                        .size(13)
                        .color(color!(0x999999)),
                ]
                .spacing(16)
                .align_x(Alignment::Center),
            )
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
        };
        let editing = self
            .active_document()
            .is_some_and(|doc| doc.content.is_editing());
        let formatting = row![
            format_button("H1", "제목 1", inline_editor::Format::Heading1, editing),
            format_button("H2", "제목 2", inline_editor::Format::Heading2, editing),
            format_button("B", "굵게", inline_editor::Format::Bold, editing),
            format_button("I", "기울임", inline_editor::Format::Italic, editing),
            format_button("S", "취소선", inline_editor::Format::Strikethrough, editing),
            format_button(
                "•",
                "글머리 목록",
                inline_editor::Format::BulletList,
                editing
            ),
            format_button(
                "1.",
                "번호 목록",
                inline_editor::Format::NumberedList,
                editing
            ),
            format_button("❯", "인용", inline_editor::Format::Quote, editing),
            format_button(
                "</>",
                "인라인 코드",
                inline_editor::Format::InlineCode,
                editing
            ),
            format_button(
                "{ }",
                "코드 블록",
                inline_editor::Format::CodeBlock,
                editing
            ),
            format_button("URL", "링크", inline_editor::Format::Link, editing),
            format_button(
                "[[]]",
                "위키 링크",
                inline_editor::Format::WikiLink,
                editing,
            ),
            text(if editing {
                ""
            } else {
                "블록을 선택하면 서식을 적용할 수 있습니다."
            })
            .size(12)
            .color(color!(0x999999)),
        ]
        .spacing(2)
        .align_y(Alignment::Center);
        let mut main = column![tab_bar];
        if !reading_mode {
            main = main.push(
                container(
                    scrollable(formatting)
                        .direction(scrollable::Direction::Horizontal(
                            scrollable::Scrollbar::default(),
                        ))
                        .width(Length::Fill),
                )
                .padding([3, 10])
                .width(Length::Fill)
                .style(|_| container::background(color!(0x252526))),
            );
        }
        main = main.push(
            container(text(breadcrumb).size(12).color(color!(0xaaaaaa)))
                .padding([7, 16])
                .width(Length::Fill),
        );
        if let Some(dialog) = &self.dialog {
            main = main.push(self.dialog_view(dialog));
        }
        main = main.push(editor);

        let mut workspace = row![activity_bar].height(Length::Fill);
        if self.sidebar_visible {
            workspace = workspace.push(sidebar).push(
                mouse_area(
                    container(space::horizontal())
                        .width(SIDEBAR_RESIZE_HANDLE_WIDTH)
                        .height(Length::Fill)
                        .style(|_| container::background(color!(0x3c3c3c))),
                )
                .on_press(Message::StartSidebarResize)
                .interaction(iced::mouse::Interaction::ResizingHorizontally),
            );
        }
        workspace = workspace.push(
            container(main)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(|_| container::background(color!(0x1e1e1e))),
        );

        let status_bar = container(
            row![
                text(&self.status).size(12).width(Length::Fill),
                text(if self.active.is_some() {
                    "Markdown   UTF-8"
                } else {
                    "UTF-8"
                })
                .size(12),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .padding([5, 12])
        .width(Length::Fill)
        .style(|_| container::Style {
            background: Some(color!(0x007acc).into()),
            text_color: Some(Color::WHITE),
            ..container::Style::default()
        });

        mouse_area(column![title_bar, workspace, status_bar,].height(Length::Fill))
            .on_press(Message::ClickAway)
            .into()
    }

    fn dialog_view<'a>(&'a self, dialog: &'a Dialog) -> Element<'a, Message> {
        let content: Element<'a, Message> = match dialog {
            Dialog::Input { kind, value } => {
                let title = match kind {
                    InputKind::NewFile => "새 마크다운 파일 이름",
                    InputKind::NewFolder => "새 폴더 이름",
                    InputKind::Rename => "새 이름",
                };
                column![
                    text(title).size(17),
                    text_input("이름을 입력하세요", value)
                        .on_input(Message::InputChanged)
                        .on_submit(Message::SubmitInput),
                    row![
                        button("확인").on_press(Message::SubmitInput),
                        button("취소").on_press(Message::CancelDialog)
                    ]
                    .spacing(8),
                ]
                .spacing(8)
                .into()
            }
            Dialog::Delete { path, directory } => column![
                text(format!("정말 삭제할까요? {}", path.display())).size(16),
                text(if *directory {
                    "빈 폴더만 삭제할 수 있습니다."
                } else {
                    "삭제한 파일은 복구할 수 없습니다."
                })
                .size(14),
                row![
                    button("삭제").on_press(Message::ConfirmDelete),
                    button("취소").on_press(Message::CancelDialog)
                ]
                .spacing(8),
            ]
            .spacing(8)
            .into(),
            Dialog::WikiLinkMatches(paths) => {
                let mut choices = column![].spacing(4);
                for path in paths {
                    let label = self
                        .root
                        .as_ref()
                        .and_then(|root| path.strip_prefix(root).ok())
                        .unwrap_or(path)
                        .display()
                        .to_string();
                    choices = choices.push(
                        button(text(label).size(14))
                            .on_press(Message::SelectWikiLink(path.clone()))
                            .width(Length::Fill)
                            .padding(6),
                    );
                }
                column![
                    text("같은 이름의 페이지가 여러 개 있습니다. 열 페이지를 선택하세요.").size(16),
                    scrollable(choices).height(240),
                    button("취소").on_press(Message::CancelDialog),
                ]
                .spacing(8)
                .into()
            }
            Dialog::Unsaved { path, .. } => column![
                text(format!("저장하지 않은 변경이 있습니다: {}", path.display())).size(17),
                row![
                    button("저장 후 계속").on_press(Message::SaveAndContinue),
                    button("변경 버리고 계속").on_press(Message::DiscardAndContinue),
                    button("취소").on_press(Message::CancelDialog)
                ]
                .spacing(8),
            ]
            .spacing(8)
            .into(),
        };
        container(content)
            .padding(12)
            .width(Length::Fill)
            .style(container::rounded_box)
            .into()
    }
}

fn font_scale_delta(key: keyboard::Key<&str>, modified_key: keyboard::Key<&str>) -> Option<f32> {
    for key in [modified_key, key] {
        match key {
            keyboard::Key::Character("+") | keyboard::Key::Character("=") => {
                return Some(FONT_SCALE_STEP);
            }
            keyboard::Key::Character("-") | keyboard::Key::Character("−") => {
                return Some(-FONT_SCALE_STEP);
            }
            _ => {}
        }
    }
    None
}

fn parse_browser_url(target: &str) -> Result<url::Url, String> {
    let url = url::Url::parse(target).map_err(|error| error.to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("http 또는 https URL만 브라우저에서 열 수 있습니다.".into());
    }
    Ok(url)
}

fn printable_html(markdown: &str, document_path: &Path) -> Result<String, String> {
    let parent = document_path
        .parent()
        .ok_or("문서 폴더를 확인할 수 없습니다.")?;
    let base_url = url::Url::from_directory_path(parent)
        .map_err(|()| "문서 폴더 경로를 인쇄 페이지에 사용할 수 없습니다.")?;
    let base_url = base_url
        .as_str()
        .replace('&', "&amp;")
        .replace('"', "&quot;");
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
    let mut rendered = String::new();
    html::push_html(&mut rendered, Parser::new_ext(markdown, options));
    let rendered = ammonia::clean(&rendered);
    Ok(format!(
        r#"<!doctype html>
<html lang="ko">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<base href="{base_url}">
<title>Markdown 인쇄</title>
<style>
body {{ color: #222; font: 16px/1.6 sans-serif; margin: 32px auto; max-width: 860px; padding: 0 24px; }}
img {{ height: auto; max-width: 100%; }}
pre {{ overflow-wrap: anywhere; white-space: pre-wrap; }}
table {{ border-collapse: collapse; }}
th, td {{ border: 1px solid #888; padding: 4px 8px; }}
@media print {{ body {{ margin: 0; max-width: none; padding: 0; }} }}
</style>
<script>window.addEventListener("load", () => window.print());</script>
</head>
<body>{rendered}</body>
</html>"#
    ))
}

fn sidebar_resize_event(
    event: iced::event::Event,
    _status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            Some(Message::SidebarPointerMoved(position.x))
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left))
        | iced::Event::Mouse(iced::mouse::Event::CursorLeft) => Some(Message::EndSidebarResize),
        _ => None,
    }
}

fn chrome_button<'a>(
    label: impl Into<String>,
    message: Message,
    selected: bool,
) -> iced::widget::Button<'a, Message> {
    button(text(label.into()).size(13))
        .on_press(message)
        .padding([6, 8])
        .style(move |_, status| chrome_button_style(status, selected))
}

fn format_button(
    label: &'static str,
    description: &'static str,
    format: inline_editor::Format,
    enabled: bool,
) -> Element<'static, Message> {
    tooltip(
        button(text(label).size(13))
            .on_press_maybe(enabled.then_some(Message::Format(format)))
            .padding([5, 9])
            .style(|_, status| {
                let mut style = chrome_button_style(status, false);
                if matches!(status, button::Status::Disabled) {
                    style.text_color = color!(0x666666);
                }
                style
            }),
        text(description).size(12),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .style(container::rounded_box)
    .into()
}

fn icon_button(
    icon: iced::widget::Text<'static>,
    label: &'static str,
    message: Message,
    selected: bool,
) -> Element<'static, Message> {
    icon_button_maybe(icon, label, Some(message), selected)
}

fn icon_button_maybe(
    icon: iced::widget::Text<'static>,
    label: &'static str,
    message: Option<Message>,
    selected: bool,
) -> Element<'static, Message> {
    tooltip(
        button(icon.size(16))
            .on_press_maybe(message)
            .padding(9)
            .style(move |_, status| chrome_button_style(status, selected)),
        text(label).size(12),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .style(container::rounded_box)
    .into()
}

fn chrome_button_style(status: button::Status, selected: bool) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => Some(color!(0x454545)),
        _ if selected => Some(color!(0x37373d)),
        _ => None,
    };
    button::Style {
        background: background.map(Into::into),
        text_color: color!(0xcccccc),
        ..button::Style::default()
    }
}

fn menu_button<'a>(label: &'a str, message: Message) -> iced::widget::Button<'a, Message> {
    button(text(label).size(14))
        .width(Length::Fill)
        .on_press(message)
}

fn explorer_context_menu<'a>(
    underlay: impl Into<Element<'a, Message>>,
    path: PathBuf,
    actions: Vec<(&'static str, ExplorerContextAction)>,
) -> Element<'a, Message> {
    ContextMenu::new(underlay, move || {
        let mut menu = column![].spacing(2);
        for (label, action) in &actions {
            menu = menu.push(
                button(text(*label).size(13))
                    .on_press(Message::ExplorerContextAction {
                        path: path.clone(),
                        action: *action,
                    })
                    .width(Length::Fill)
                    .padding([6, 12])
                    .style(|_, status| chrome_button_style(status, false)),
            );
        }
        container(menu)
            .width(Length::Fixed(160.0))
            .padding(4)
            .style(|_| container::background(color!(0x252526)))
            .into()
    })
    .into()
}

fn app_icon() -> Result<iced::window::Icon, Box<dyn std::error::Error>> {
    let image = image::load_from_memory_with_format(
        include_bytes!("../assets/cozysoft.ico"),
        image::ImageFormat::Ico,
    )?
    .into_rgba8();
    let (width, height) = image.dimensions();
    Ok(iced::window::icon::from_rgba(
        image.into_raw(),
        width,
        height,
    )?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let window_settings = iced::window::Settings {
        icon: Some(app_icon()?),
        ..iced::window::Settings::default()
    };
    #[cfg(target_os = "linux")]
    let window_settings = {
        let mut settings = window_settings;
        settings.platform_specific.application_id =
            std::env::var("FLATPAK_ID").unwrap_or_else(|_| "cozysoft-markdown-studio".into());
        settings
    };

    iced::application(App::default, App::update, App::view)
        .title("Markdown Studio")
        .theme(Theme::Dark)
        .default_font(Font::with_name("Malgun Gothic"))
        .font(iced_fonts::CODICON_FONT_BYTES)
        .window(window_settings)
        .window_size(iced::Size::new(1000.0, 640.0))
        .exit_on_close_request(false)
        .subscription(App::subscription)
        .run()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_icon_decodes_for_the_window() {
        let (_, size) = app_icon().unwrap().into_raw();
        assert_eq!((size.width, size.height), (256, 256));
    }

    fn opened_app(root: &Path, path: &Path) -> App {
        let mut app = App {
            root: Some(root.to_path_buf()),
            ..App::default()
        };
        app.refresh().unwrap();
        app.open_file(path.to_path_buf());
        app
    }

    fn edit_active(app: &mut App, value: &str) {
        let path = app.active_document().unwrap().path.clone();
        let _ = app.update(Message::Inline(
            path.clone(),
            inline_editor::Message::Select(0),
        ));
        let _ = app.update(Message::Inline(
            path,
            inline_editor::Message::Edit(iced::widget::text_editor::Action::Edit(
                iced::widget::text_editor::Edit::Paste(std::sync::Arc::new(value.into())),
            )),
        ));
    }

    #[test]
    fn opening_preserves_line_endings_and_is_not_dirty() {
        for contents in ["", "one", "one\n", "one\r\ntwo\r\n"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("note.md");
            fs::write(&path, contents).unwrap();
            let app = opened_app(dir.path(), &path);
            assert_eq!(app.active_document().unwrap().content.markdown(), contents);
            assert!(!app.active_document().unwrap().dirty());
        }
    }

    #[test]
    fn toggling_explorer_preserves_document_and_unsaved_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "original").unwrap();
        let mut app = opened_app(dir.path(), &path);
        edit_active(&mut app, "edited");
        let _ = app.update(Message::ToggleSidebar);
        assert!(!app.sidebar_visible);
        assert!(app.active_document().unwrap().dirty());
        assert_eq!(
            app.active_document().unwrap().content.markdown(),
            "editedoriginal"
        );
        let _ = app.update(Message::ToggleSidebar);
        assert!(app.sidebar_visible);
        assert_eq!(app.active_document().unwrap().path, path);
    }

    #[test]
    fn escape_finishes_inline_editing_without_discarding_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "original").unwrap();
        let mut app = opened_app(dir.path(), &path);
        edit_active(&mut app, "edited ");

        let escape = keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::Escape),
            modified_key: keyboard::Key::Named(keyboard::key::Named::Escape),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::default(),
            text: None,
            repeat: false,
        };
        let _ = app.update(Message::Keyboard(escape));

        let document = app.active_document().unwrap();
        assert!(!document.content.is_editing());
        assert_eq!(document.content.markdown(), "edited original");
        assert!(document.dirty());
    }

    #[test]
    fn raw_source_view_toggles_without_changing_unsaved_markdown() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "original").unwrap();
        let mut app = opened_app(dir.path(), &path);
        edit_active(&mut app, "# edited\n\n");

        let markdown = app.active_document().unwrap().content.markdown();
        assert!(!app.active_document().unwrap().content.is_source_view());
        let _ = app.update(Message::ToggleSourceView);
        assert!(app.active_document().unwrap().content.is_source_view());
        assert_eq!(app.active_document().unwrap().content.markdown(), markdown);

        let _ = app.update(Message::Inline(
            path.clone(),
            inline_editor::Message::SourceEdit(iced::widget::text_editor::Action::Edit(
                iced::widget::text_editor::Edit::Paste(std::sync::Arc::new("source ".into())),
            )),
        ));
        let edited = format!("source {markdown}");
        assert_eq!(app.active_document().unwrap().content.markdown(), edited);
        assert!(app.active_document().unwrap().dirty());

        let _ = app.update(Message::ToggleSourceView);
        assert!(!app.active_document().unwrap().content.is_source_view());
        assert_eq!(app.active_document().unwrap().content.markdown(), edited);
        assert!(app.save());
        assert_eq!(fs::read_to_string(path).unwrap(), edited);
    }

    #[test]
    fn reading_mode_commits_inline_edits_and_blocks_further_editing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "original").unwrap();
        let mut app = opened_app(dir.path(), &path);
        edit_active(&mut app, " edited");

        let _ = app.update(Message::ToggleReadingMode);
        let document = app.active_document().unwrap();
        assert!(app.reading_mode);
        assert!(!document.content.is_editing());
        assert_eq!(document.content.markdown(), " editedoriginal");
        assert!(document.dirty());

        let _ = app.update(Message::Inline(
            path.clone(),
            inline_editor::Message::Select(0),
        ));
        let _ = app.update(Message::Format(inline_editor::Format::Bold));
        let document = app.active_document().unwrap();
        assert!(!document.content.is_editing());
        assert_eq!(document.content.markdown(), " editedoriginal");

        let _ = app.update(Message::ToggleReadingMode);
        let _ = app.update(Message::Inline(path, inline_editor::Message::Select(0)));
        assert!(!app.reading_mode);
        assert!(app.active_document().unwrap().content.is_editing());
    }

    #[test]
    fn reading_mode_persists_across_page_and_tab_navigation() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("current.md");
        let next = dir.path().join("next.md");
        let other = dir.path().join("other.md");
        fs::write(&current, "See [[next]].").unwrap();
        fs::write(&next, "Next page").unwrap();
        fs::write(&other, "Other page").unwrap();
        let mut app = opened_app(dir.path(), &current);
        app.open_file(other.clone());
        edit_active(&mut app, " draft");
        let _ = app.update(Message::SelectTab(current.clone()));
        let _ = app.update(Message::ToggleReadingMode);
        assert!(app.reading_mode);

        let _ = app.update(Message::Inline(
            current.clone(),
            inline_editor::Message::OpenWikiLink("next".into()),
        ));
        assert_eq!(app.active_document().unwrap().path, next);
        assert!(app.reading_mode);

        let _ = app.update(Message::SelectTab(other));
        let document = app.active_document().unwrap();
        assert!(app.reading_mode);
        assert!(!document.content.is_editing());
        assert_eq!(document.content.markdown(), " draftOther page");
        assert!(document.dirty());
    }

    #[test]
    fn command_plus_and_minus_adjust_document_font_scale() {
        let mut app = App::default();
        let key_event = |character: &str, modifiers| keyboard::Event::KeyPressed {
            key: keyboard::Key::Character(character.into()),
            modified_key: keyboard::Key::Character(character.into()),
            physical_key: keyboard::key::Physical::Code(if character == "-" {
                keyboard::key::Code::Minus
            } else {
                keyboard::key::Code::Equal
            }),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        };

        let _ = app.update(Message::Keyboard(key_event(
            "+",
            keyboard::Modifiers::COMMAND,
        )));
        assert!((app.font_scale - 1.1).abs() < f32::EPSILON);
        let _ = app.update(Message::Keyboard(key_event(
            "-",
            keyboard::Modifiers::COMMAND,
        )));
        assert!((app.font_scale - 1.0).abs() < f32::EPSILON);

        let _ = app.update(Message::Keyboard(key_event("+", keyboard::Modifiers::NONE)));
        assert!((app.font_scale - 1.0).abs() < f32::EPSILON);

        for _ in 0..30 {
            app.adjust_font_scale(FONT_SCALE_STEP);
        }
        assert_eq!(app.font_scale, FONT_SCALE_MAX);
        for _ in 0..40 {
            app.adjust_font_scale(-FONT_SCALE_STEP);
        }
        assert_eq!(app.font_scale, FONT_SCALE_MIN);
    }

    #[test]
    fn reading_selection_is_copyable_and_cleared_when_context_changes() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.md");
        let second = dir.path().join("second.md");
        fs::write(&first, "첫 번째").unwrap();
        fs::write(&second, "두 번째").unwrap();
        let mut app = opened_app(dir.path(), &first);
        app.open_file(second.clone());
        let _ = app.update(Message::ToggleReadingMode);

        let _ = app.update(Message::Inline(
            second.clone(),
            inline_editor::Message::TextSelection(selectable_text::SelectionEvent::Started(0)),
        ));
        let _ = app.update(Message::Inline(
            second.clone(),
            inline_editor::Message::TextSelection(selectable_text::SelectionEvent::Changed {
                anchor: 0,
                extent: "두 번째".len(),
                text: "두 번째".into(),
            }),
        ));
        assert_eq!(app.reading_selection.as_deref(), Some("두 번째"));
        assert_eq!(app.reading_selection_range, Some((0, "두 번째".len())));
        assert!(app.copy_reading_selection().is_some());

        let _ = app.update(Message::SelectTab(first.clone()));
        assert_eq!(app.reading_selection, None);

        let _ = app.update(Message::Inline(
            first.clone(),
            inline_editor::Message::TextSelection(selectable_text::SelectionEvent::Started(0)),
        ));
        let _ = app.update(Message::Inline(
            first,
            inline_editor::Message::TextSelection(selectable_text::SelectionEvent::Changed {
                anchor: 0,
                extent: "선택".len(),
                text: "선택".into(),
            }),
        ));
        assert_eq!(app.reading_selection.as_deref(), Some("선택"));
        let _ = app.update(Message::ToggleReadingMode);
        assert_eq!(app.reading_selection, None);
        assert!(app.copy_reading_selection().is_none());
    }

    #[test]
    fn entering_reading_mode_finishes_raw_source_editing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "original").unwrap();
        let mut app = opened_app(dir.path(), &path);
        let _ = app.update(Message::ToggleSourceView);
        let _ = app.update(Message::Inline(
            path.clone(),
            inline_editor::Message::SourceEdit(iced::widget::text_editor::Action::Edit(
                iced::widget::text_editor::Edit::Paste(std::sync::Arc::new("edited ".into())),
            )),
        ));

        let _ = app.update(Message::ToggleReadingMode);

        let document = app.active_document().unwrap();
        assert!(app.reading_mode);
        assert!(!document.content.is_source_view());
        assert_eq!(document.content.markdown(), "edited original");
    }

    #[test]
    fn browser_links_only_accept_http_and_https_urls() {
        assert_eq!(
            parse_browser_url("https://example.com/path")
                .unwrap()
                .scheme(),
            "https"
        );
        assert_eq!(
            parse_browser_url("http://example.com").unwrap().scheme(),
            "http"
        );
        for target in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "mailto:user@example.com",
            "https://?missing-host",
        ] {
            assert!(parse_browser_url(target).is_err(), "{target}");
        }
    }

    #[test]
    fn printable_html_renders_markdown_and_sanitizes_raw_html() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let html = printable_html(
            "# Title\n\n<script>alert(1)</script>\n\n![image](attachments/image.png)",
            &path,
        )
        .unwrap();

        assert!(html.contains("<h1>Title</h1>"));
        assert!(html.contains("window.print()"));
        assert!(html.contains("<base href=\"file://"));
        assert!(html.contains("attachments/image.png"));
        assert!(!html.contains("<script>alert"));
        assert!(!html.contains("onerror="));
    }

    #[test]
    fn sidebar_width_tracks_drag_and_stays_within_limits() {
        let mut app = App::default();
        let _ = app.update(Message::StartSidebarResize);
        let _ = app.update(Message::SidebarPointerMoved(500.0));
        assert_eq!(app.sidebar_width, 443.0);
        let _ = app.update(Message::EndSidebarResize);
        let _ = app.update(Message::SidebarPointerMoved(100.0));
        assert_eq!(app.sidebar_width, 443.0);

        let _ = app.update(Message::StartSidebarResize);
        let _ = app.update(Message::SidebarPointerMoved(1000.0));
        assert_eq!(app.sidebar_width, SIDEBAR_MAX_WIDTH);
        let _ = app.update(Message::EndSidebarResize);
        let _ = app.update(Message::StartSidebarResize);
        let _ = app.update(Message::SidebarPointerMoved(0.0));
        assert_eq!(app.sidebar_width, SIDEBAR_MIN_WIDTH);
        let _ = app.update(Message::EndSidebarResize);
    }

    #[test]
    fn switching_reuses_tabs_and_preserves_each_draft() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.md");
        let second = dir.path().join("second.md");
        fs::write(&first, "original").unwrap();
        fs::write(&second, "second").unwrap();
        let mut app = opened_app(dir.path(), &first);
        edit_active(&mut app, "unsaved");
        let _ = app.update(Message::OpenFile(second.clone()));
        assert!(app.dialog.is_none());
        edit_active(&mut app, "changed");
        let _ = app.update(Message::OpenFile(first.clone()));
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(
            app.active_document().unwrap().content.markdown(),
            "unsavedoriginal"
        );
        let _ = app.update(Message::SelectTab(second.clone()));
        assert_eq!(
            app.active_document().unwrap().content.markdown(),
            "changedsecond"
        );
        assert!(app.tabs.iter().all(Document::dirty));
        assert!(app.save());
        assert_eq!(fs::read_to_string(second).unwrap(), "changedsecond");
        assert!(app.tabs[0].dirty());
        assert!(!app.tabs[1].dirty());
    }

    #[test]
    fn toolbar_formats_only_the_active_tabs_selected_block() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.md");
        let second = dir.path().join("second.md");
        fs::write(&first, "first").unwrap();
        fs::write(&second, "second").unwrap();
        let mut app = opened_app(dir.path(), &first);
        let _ = app.update(Message::Inline(
            first.clone(),
            inline_editor::Message::Select(0),
        ));
        app.open_file(second.clone());
        let _ = app.update(Message::Inline(
            second.clone(),
            inline_editor::Message::Select(0),
        ));
        let _ = app.update(Message::Format(inline_editor::Format::Heading1));
        assert_eq!(app.tabs[0].content.markdown(), "first");
        assert_eq!(app.tabs[1].content.markdown(), "# second");
        assert!(!app.tabs[0].dirty());
        assert!(app.tabs[1].dirty());
        assert!(app.save());
        assert_eq!(fs::read_to_string(second).unwrap(), "# second");
    }

    #[test]
    fn creating_and_closing_tabs_keeps_other_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.md");
        fs::write(&first, "original").unwrap();
        let mut app = opened_app(dir.path(), &first);
        edit_active(&mut app, "draft");
        app.selected = Some(dir.path().to_path_buf());
        let _ = app.update(Message::NewFile);
        let _ = app.update(Message::InputChanged("new".into()));
        let _ = app.update(Message::SubmitInput);
        let second = dir.path().join("new.md");
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active_document().unwrap().path, second);
        let _ = app.update(Message::CloseTab(second));
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.active_document().unwrap().path, first);
        assert_eq!(
            app.active_document().unwrap().content.markdown(),
            "draftoriginal"
        );
        assert!(app.active_document().unwrap().dirty());
    }

    #[test]
    fn deleting_an_inactive_dirty_tab_does_not_close_the_active_tab() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.md");
        let second = dir.path().join("second.md");
        fs::write(&first, "one").unwrap();
        fs::write(&second, "two").unwrap();
        let mut app = opened_app(dir.path(), &first);
        edit_active(&mut app, "draft");
        let _ = app.update(Message::OpenFile(second.clone()));
        app.selected = Some(first.clone());
        let _ = app.update(Message::Delete);
        let _ = app.update(Message::ConfirmDelete);
        assert!(matches!(&app.dialog, Some(Dialog::Unsaved { path, .. }) if path == &first));
        let _ = app.update(Message::DiscardAndContinue);
        assert!(!first.exists());
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.active_document().unwrap().path, second);
    }

    #[test]
    fn closing_inactive_dirty_tab_handles_conflict_without_losing_draft() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.md");
        let second = dir.path().join("second.md");
        fs::write(&first, "original").unwrap();
        fs::write(&second, "second").unwrap();
        let mut app = opened_app(dir.path(), &first);
        edit_active(&mut app, "unsaved");
        let _ = app.update(Message::OpenFile(second.clone()));
        fs::write(&first, "external").unwrap();
        let _ = app.update(Message::CloseTab(first.clone()));
        assert!(matches!(&app.dialog, Some(Dialog::Unsaved { path, .. }) if path == &first));
        let _ = app.update(Message::SaveAndContinue);
        assert!(matches!(app.dialog, Some(Dialog::Unsaved { .. })));
        assert_eq!(fs::read_to_string(&first).unwrap(), "external");
        assert_eq!(app.tabs[0].content.markdown(), "unsavedoriginal");
        let _ = app.update(Message::CancelDialog);
        assert_eq!(app.active_document().unwrap().path, second);
        assert_eq!(app.tabs.len(), 2);
        let _ = app.update(Message::CloseTab(first));
        let _ = app.update(Message::DiscardAndContinue);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.active_document().unwrap().path, second);
    }

    #[test]
    fn exit_prompts_each_dirty_tab_and_cancel_preserves_discarded_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.md");
        let second = dir.path().join("second.md");
        fs::write(&first, "one").unwrap();
        fs::write(&second, "two").unwrap();
        let mut app = opened_app(dir.path(), &first);
        edit_active(&mut app, "A");
        let _ = app.update(Message::OpenFile(second.clone()));
        edit_active(&mut app, "B");
        let _ = app.update(Message::Close);
        assert!(matches!(&app.dialog, Some(Dialog::Unsaved { path, .. }) if path == &first));
        let _ = app.update(Message::DiscardAndContinue);
        assert!(matches!(&app.dialog, Some(Dialog::Unsaved { path, .. }) if path == &second));
        let _ = app.update(Message::CancelDialog);
        assert_eq!(app.tabs[0].content.markdown(), "Aone");
        assert_eq!(app.tabs[1].content.markdown(), "Btwo");
        assert!(app.tabs.iter().all(Document::dirty));
        let _ = app.update(Message::Close);
        let _ = app.update(Message::SaveAndContinue);
        assert_eq!(fs::read_to_string(&first).unwrap(), "Aone");
        assert!(matches!(&app.dialog, Some(Dialog::Unsaved { path, .. }) if path == &second));
        let _ = app.update(Message::DiscardAndContinue);
        assert!(app.dialog.is_none());
    }

    #[test]
    fn rename_folder_keeps_all_open_documents_and_unsaved_content() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("old");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("note.md");
        let other = folder.join("other.md");
        fs::write(&path, "original").unwrap();
        fs::write(&other, "other").unwrap();
        let mut app = opened_app(dir.path(), &path);
        edit_active(&mut app, "unsaved");
        let _ = app.update(Message::OpenFile(other));
        app.expanded.insert(folder.clone());
        app.refresh().unwrap();
        app.selected = Some(folder);
        app.submit_input(InputKind::Rename, "new").unwrap();
        let renamed = dir.path().join("new").join("note.md");
        assert_eq!(app.tabs[0].path, renamed);
        assert_eq!(
            app.active_document().unwrap().path,
            dir.path().join("new").join("other.md")
        );
        assert!(app.tabs[0].dirty());
        let _ = app.update(Message::SelectTab(renamed.clone()));
        assert!(app.save());
        assert_eq!(fs::read_to_string(renamed).unwrap(), "unsavedoriginal");
    }

    #[test]
    fn double_clicking_tree_files_and_folders_starts_rename() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.md");
        let folder = dir.path().join("docs");
        fs::write(&file, "").unwrap();
        fs::create_dir(&folder).unwrap();
        let mut app = App {
            root: Some(dir.path().to_path_buf()),
            ..App::default()
        };
        app.refresh().unwrap();

        for path in [&file, &folder] {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let _ = app.update(Message::RenameEntry(path.to_path_buf()));
            assert_eq!(
                app.inline_rename.as_ref(),
                Some(&(path.to_path_buf(), name))
            );
            assert!(app.dialog.is_none());
            let _ = app.update(Message::CancelInlineRename);
        }
    }

    #[test]
    fn explorer_context_actions_use_the_targeted_item() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("docs");
        let file = dir.path().join("note.md");
        fs::create_dir(&folder).unwrap();
        fs::write(&file, "").unwrap();
        let mut app = App {
            root: Some(dir.path().to_path_buf()),
            ..App::default()
        };
        app.refresh().unwrap();

        let _ = app.update(Message::ExplorerContextAction {
            path: folder.clone(),
            action: ExplorerContextAction::NewFile,
        });
        assert_eq!(app.selected.as_ref(), Some(&folder));
        assert!(matches!(
            &app.dialog,
            Some(Dialog::Input {
                kind: InputKind::NewFile,
                ..
            })
        ));

        let _ = app.update(Message::CancelDialog);
        let _ = app.update(Message::ExplorerContextAction {
            path: file.clone(),
            action: ExplorerContextAction::Rename,
        });
        assert_eq!(app.selected.as_ref(), Some(&file));
        assert!(matches!(
            &app.dialog,
            Some(Dialog::Input {
                kind: InputKind::Rename,
                ..
            })
        ));
    }

    #[test]
    fn inline_rename_commits_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.md");
        let renamed = dir.path().join("renamed.md");
        fs::write(&file, "").unwrap();
        let mut app = App {
            root: Some(dir.path().to_path_buf()),
            ..App::default()
        };
        app.refresh().unwrap();
        let _ = app.update(Message::RenameEntry(file.clone()));
        let _ = app.update(Message::RenameInputChanged("renamed.md".into()));
        let _ = app.update(Message::SubmitInlineRename);

        assert!(renamed.exists());
        assert!(!file.exists());
        assert!(app.inline_rename.is_none());
        assert_eq!(app.selected.as_ref(), Some(&renamed));
    }

    #[test]
    fn clicking_away_commits_inline_rename() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("note.md");
        let renamed = dir.path().join("renamed.md");
        fs::write(&file, "").unwrap();
        let mut app = App {
            root: Some(dir.path().to_path_buf()),
            ..App::default()
        };
        app.refresh().unwrap();
        let _ = app.update(Message::RenameEntry(file.clone()));
        let _ = app.update(Message::RenameInputChanged("renamed.md".into()));
        let _ = app.update(Message::ClickAway);

        assert!(renamed.exists());
        assert!(!file.exists());
        assert!(app.inline_rename.is_none());
    }

    #[test]
    fn attachments_persist_with_tabs_and_folder_rename() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("old");
        fs::create_dir(&folder).unwrap();
        let first = folder.join("first.md");
        let second = folder.join("second.md");
        let source = dir.path().join("한글 #.txt");
        fs::write(&first, "first").unwrap();
        fs::write(&second, "second").unwrap();
        fs::write(&source, "attachment").unwrap();
        let mut app = opened_app(dir.path(), &first);
        edit_active(&mut app, "draft ");
        let markdown = files::copy_attachment(&first, &source).unwrap();
        app.tabs[0].content.append_attachment(&markdown).unwrap();
        let expected = format!("draft first\n\n{markdown}\n");
        assert_eq!(app.tabs[0].content.markdown(), expected);
        assert!(app.tabs[0].dirty());
        app.open_file(second.clone());
        assert_eq!(app.active_document().unwrap().content.markdown(), "second");
        app.selected = Some(folder);
        app.submit_input(InputKind::Rename, "new").unwrap();
        let renamed = dir.path().join("new").join("first.md");
        app.select_tab(&renamed);
        assert!(app.save());
        assert_eq!(fs::read_to_string(&renamed).unwrap(), expected);
        assert_eq!(
            fs::read(
                dir.path()
                    .join("new")
                    .join("attachments")
                    .join("한글 #.txt")
            )
            .unwrap(),
            b"attachment"
        );
        let reopened = Document::new(renamed, expected.clone());
        assert_eq!(reopened.content.markdown(), expected);
        assert!(!reopened.dirty());
    }

    #[test]
    fn opening_invalid_attachment_reports_error_without_changing_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let source = "[파일](attachments/missing.pdf)";
        fs::write(&path, source).unwrap();
        fs::create_dir(dir.path().join("attachments")).unwrap();
        let mut app = opened_app(dir.path(), &path);
        let _ = app.update(Message::Inline(
            path,
            inline_editor::Message::OpenAttachment("attachments/missing.pdf".into()),
        ));
        assert!(app.status.starts_with("첨부 파일 열기 실패:"));
        assert_eq!(app.active_document().unwrap().content.markdown(), source);
        assert!(!app.active_document().unwrap().dirty());
    }

    #[test]
    fn opening_attachment_image_displays_it_in_the_editor_area() {
        let dir = tempfile::tempdir().unwrap();
        let attachments = dir.path().join("attachments");
        fs::create_dir(&attachments).unwrap();
        let path = attachments.join("preview.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
            .save(&path)
            .unwrap();
        let document = dir.path().join("note.md");
        fs::write(&document, "# note").unwrap();

        let mut app = opened_app(dir.path(), &document);
        app.open_file(path.clone());

        let (shown_path, preview) = app.image_preview.as_ref().unwrap();
        assert_eq!(shown_path, &path);
        assert!(preview.is_ok());
        assert_eq!(app.active_document().unwrap().path, document);
        let _ = app.view();
    }

    #[test]
    fn clicking_a_wikilink_opens_the_markdown_target() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("current.md");
        let target = dir.path().join("target.md");
        fs::write(&current, "[[target]]").unwrap();
        fs::write(&target, "# Target").unwrap();
        let mut app = opened_app(dir.path(), &current);

        let _ = app.update(Message::Inline(
            current,
            inline_editor::Message::OpenWikiLink("target".into()),
        ));

        assert_eq!(app.active_document().unwrap().path, target);
        assert_eq!(app.tabs.len(), 2);
    }

    #[test]
    fn ambiguous_wikilinks_show_matches_and_open_the_selected_page() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("current.md");
        let first_folder = dir.path().join("first");
        let second_folder = dir.path().join("second");
        fs::create_dir(&first_folder).unwrap();
        fs::create_dir(&second_folder).unwrap();
        let first = first_folder.join("target.md");
        let second = second_folder.join("target.md");
        fs::write(&current, "[[target]]").unwrap();
        fs::write(&first, "first").unwrap();
        fs::write(&second, "second").unwrap();
        let mut app = opened_app(dir.path(), &current);

        let _ = app.update(Message::Inline(
            current,
            inline_editor::Message::OpenWikiLink("target".into()),
        ));

        assert!(matches!(
            &app.dialog,
            Some(Dialog::WikiLinkMatches(paths)) if paths == &[first.clone(), second.clone()]
        ));
        assert_eq!(
            app.active_document().unwrap().path,
            dir.path().join("current.md")
        );

        let _ = app.update(Message::SelectWikiLink(second.clone()));
        assert!(app.dialog.is_none());
        assert_eq!(app.active_document().unwrap().path, second);
        assert_eq!(app.tabs.len(), 2);
    }

    #[test]
    fn creates_edits_saves_and_deletes_a_document() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App {
            root: Some(dir.path().to_path_buf()),
            selected: Some(dir.path().to_path_buf()),
            ..App::default()
        };
        app.refresh().unwrap();

        let _ = app.update(Message::NewFile);
        let _ = app.update(Message::InputChanged("note".into()));
        let _ = app.update(Message::SubmitInput);
        let path = dir.path().join("note.md");
        assert_eq!(app.active_document().unwrap().path, path);
        edit_active(&mut app, "# Hello");
        assert!(app.active_document().unwrap().dirty());
        let _ = app.update(Message::Save);
        assert_eq!(fs::read_to_string(&path).unwrap(), "# Hello");
        assert!(!app.active_document().unwrap().dirty());

        let _ = app.update(Message::Delete);
        assert!(matches!(app.dialog, Some(Dialog::Delete { .. })));
        let _ = app.update(Message::ConfirmDelete);
        assert!(!path.exists());
        assert!(app.active.is_none());
    }

    #[test]
    fn deleting_edited_document_requires_both_confirmations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "original").unwrap();
        let mut app = opened_app(dir.path(), &path);
        edit_active(&mut app, "unsaved");
        let _ = app.update(Message::Delete);
        let _ = app.update(Message::ConfirmDelete);
        assert!(matches!(
            app.dialog,
            Some(Dialog::Unsaved {
                pending: Pending::Delete { .. },
                ..
            })
        ));
        let _ = app.update(Message::CancelDialog);
        assert!(path.exists());
        assert_eq!(
            app.active_document().unwrap().content.markdown(),
            "unsavedoriginal"
        );
    }
}
