use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    sync::Arc,
};

use iced::widget::markdown::Catalog as _;
use iced::{
    Alignment, Element, Font, Length, Task, Theme, color,
    widget::{
        button, column, container, image, markdown, mouse_area, row, scrollable, space, text,
        text_editor, tooltip,
    },
};
use iced_aw::ContextMenu;
use iced_fonts::codicon;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::{files, selectable_text};

#[derive(Debug, Clone)]
pub enum Message {
    Select(usize),
    Edit(text_editor::Action),
    SourceEdit(text_editor::Action),
    Finish,
    SaveAttachment(String),
    OpenAttachment(String),
    OpenUrl(String),
    OpenWikiLink(String),
    TextSelection(selectable_text::SelectionEvent),
    CopySelection,
    CopySourceSelection,
}

struct ReadingViewer {
    selection: selectable_text::SelectionContext,
}

fn scaled_markdown_settings(theme: Theme, scale: f32) -> markdown::Settings {
    let settings = markdown::Settings::from(theme);
    let scale_pixels = |size: iced::Pixels| iced::Pixels(size.0 * scale);
    markdown::Settings {
        text_size: scale_pixels(settings.text_size),
        h1_size: scale_pixels(settings.h1_size),
        h2_size: scale_pixels(settings.h2_size),
        h3_size: scale_pixels(settings.h3_size),
        h4_size: scale_pixels(settings.h4_size),
        h5_size: scale_pixels(settings.h5_size),
        h6_size: scale_pixels(settings.h6_size),
        code_size: scale_pixels(settings.code_size),
        spacing: scale_pixels(settings.spacing),
        ..settings
    }
}

fn reading_link(url: String) -> Message {
    url.strip_prefix("cozywiki:")
        .map(|target| Message::OpenWikiLink(target.to_owned()))
        .unwrap_or(Message::OpenUrl(url))
}

fn selectable_plain(
    text: String,
    size: impl Into<iced::Pixels>,
    selection: selectable_text::SelectionContext,
) -> Element<'static, Message> {
    let spans = Arc::from([iced::advanced::text::Span::new(text)]);
    selectable_text::rich(spans, size, selection, reading_link, Message::TextSelection)
}

fn highlighted_code_spans(
    code: &str,
    lines: &[markdown::Text],
    style: markdown::Style,
    font: Font,
) -> Result<Arc<[iced::advanced::text::Span<'static, String, Font>]>, String> {
    let mut spans = Vec::new();
    let mut remaining = code;

    for line in lines {
        let highlighted = line.spans(style);
        let line_text = highlighted
            .iter()
            .map(|span| span.text.as_ref())
            .collect::<String>();
        let Some(rest) = remaining.strip_prefix(&line_text) else {
            return Err("하이라이트된 코드 줄이 원문과 일치하지 않습니다.".into());
        };

        for highlighted_span in highlighted.iter() {
            let mut span =
                iced::advanced::text::Span::new(highlighted_span.text.as_ref().to_owned())
                    .font(font);
            span.font = highlighted_span.font.or(Some(font));
            span.color = highlighted_span.color;
            spans.push(span);
        }

        remaining = rest;
        let line_ending = if remaining.starts_with("\r\n") {
            Some("\r\n")
        } else if remaining.starts_with('\n') {
            Some("\n")
        } else {
            None
        };
        if let Some(line_ending) = line_ending {
            spans.push(iced::advanced::text::Span::new(line_ending.to_owned()).font(font));
            remaining = &remaining[line_ending.len()..];
        }
    }

    if !remaining.is_empty() {
        return Err("하이라이트된 코드 줄이 원문과 일치하지 않습니다.".into());
    }
    if spans.is_empty() {
        spans.push(iced::advanced::text::Span::new(code.to_owned()).font(font));
    }

    Ok(Arc::from(spans))
}

fn plain_code_spans(
    code: &str,
    font: Font,
) -> Arc<[iced::advanced::text::Span<'static, String, Font>]> {
    Arc::from([iced::advanced::text::Span::new(code.to_owned()).font(font)])
}

impl<'a> markdown::Viewer<'a, Message> for ReadingViewer {
    fn on_link_click(url: markdown::Uri) -> Message {
        reading_link(url)
    }

    fn heading(
        &self,
        settings: markdown::Settings,
        level: &'a markdown::HeadingLevel,
        text: &'a markdown::Text,
        index: usize,
    ) -> Element<'a, Message> {
        let size = match level {
            markdown::HeadingLevel::H1 => settings.h1_size,
            markdown::HeadingLevel::H2 => settings.h2_size,
            markdown::HeadingLevel::H3 => settings.h3_size,
            markdown::HeadingLevel::H4 => settings.h4_size,
            markdown::HeadingLevel::H5 => settings.h5_size,
            markdown::HeadingLevel::H6 => settings.h6_size,
        };
        let heading = selectable_text::rich(
            text.spans(settings.style),
            size,
            self.selection.clone(),
            Self::on_link_click,
            Message::TextSelection,
        );
        let top = if index > 0 {
            settings.text_size.0 / 2.0
        } else {
            0.0
        };
        container(heading)
            .padding(iced::Padding::default().top(top))
            .into()
    }

    fn paragraph(
        &self,
        settings: markdown::Settings,
        text: &markdown::Text,
    ) -> Element<'a, Message> {
        selectable_text::rich(
            text.spans(settings.style),
            settings.text_size,
            self.selection.clone(),
            Self::on_link_click,
            Message::TextSelection,
        )
    }

    fn code_block(
        &self,
        settings: markdown::Settings,
        _language: Option<&'a str>,
        code: &'a str,
        lines: &'a [markdown::Text],
    ) -> Element<'a, Message> {
        let spans = match highlighted_code_spans(
            code,
            lines,
            settings.style,
            settings.style.code_block_font,
        ) {
            Ok(spans) => spans,
            Err(error) => {
                return column![
                    text(format!("구문 하이라이트 실패: {error}")).size(12),
                    container(selectable_text::rich(
                        plain_code_spans(code, settings.style.code_block_font),
                        settings.code_size,
                        self.selection.clone(),
                        Self::on_link_click,
                        Message::TextSelection,
                    ))
                    .padding(settings.code_size / 2)
                    .class(Theme::code_block())
                ]
                .into();
            }
        };
        container(selectable_text::rich(
            spans,
            settings.code_size,
            self.selection.clone(),
            Self::on_link_click,
            Message::TextSelection,
        ))
        .padding(settings.code_size / 2)
        .class(Theme::code_block())
        .into()
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Format {
    Heading1,
    Heading2,
    Bold,
    Italic,
    Strikethrough,
    BulletList,
    NumberedList,
    Quote,
    InlineCode,
    CodeBlock,
    Link,
    WikiLink,
}

struct Attachment {
    destination: String,
    label: String,
    image: bool,
    preview: Option<Result<image::Handle, String>>,
}

struct Block {
    source: String,
    rendered: Vec<markdown::Item>,
    attachment: Option<Attachment>,
}

impl Block {
    fn new(source: String) -> Self {
        let attachment = parse_attachment(&source);
        let rendered = if requires_source_view(&source) {
            Vec::new()
        } else {
            let rendered_source = render_wiki_links(&source);
            markdown::parse(&rendered_source).collect()
        };
        Self {
            source,
            rendered,
            attachment,
        }
    }

    fn load_preview(&mut self, document: &Path) {
        if let Some(attachment) = &mut self.attachment
            && attachment.image
        {
            attachment.preview = Some(load_preview(document, &attachment.destination));
        }
    }
}

fn render_wiki_links(source: &str) -> String {
    let mut text_ranges = Vec::new();
    let mut pending_text: Option<std::ops::Range<usize>> = None;
    let mut code_depth = 0usize;
    let mut link_depth = 0usize;

    for (event, range) in Parser::new_ext(source, parser_options()).into_offset_iter() {
        if matches!(&event, Event::Text(_)) && code_depth == 0 && link_depth == 0 {
            if let Some(pending) = &mut pending_text
                && pending.end == range.start
            {
                pending.end = range.end;
            } else {
                if let Some(pending) = pending_text.take() {
                    text_ranges.push(pending);
                }
                pending_text = Some(range);
            }
        } else {
            if let Some(pending) = pending_text.take() {
                text_ranges.push(pending);
            }
            match event {
                Event::Start(Tag::CodeBlock(_)) => code_depth += 1,
                Event::End(TagEnd::CodeBlock) => code_depth = code_depth.saturating_sub(1),
                Event::Start(Tag::Link { .. } | Tag::Image { .. }) => link_depth += 1,
                Event::End(TagEnd::Link | TagEnd::Image) => {
                    link_depth = link_depth.saturating_sub(1);
                }
                _ => {}
            }
        }
    }
    if let Some(pending) = pending_text {
        text_ranges.push(pending);
    }

    let replacements: Vec<_> = text_ranges
        .into_iter()
        .filter_map(|range| {
            let text = &source[range.clone()];
            let rendered = render_wiki_text(text);
            (rendered != text).then_some((range, rendered))
        })
        .collect();

    let mut rendered = source.to_owned();
    for (range, replacement) in replacements.into_iter().rev() {
        rendered.replace_range(range, &replacement);
    }
    rendered
}

fn render_wiki_text(source: &str) -> String {
    let mut rendered = String::new();
    let mut copied_until = 0;
    let mut search_from = 0;

    while let Some(open_relative) = source[search_from..].find("[[") {
        let open = search_from + open_relative;
        let escaped = source[..open]
            .chars()
            .rev()
            .take_while(|character| *character == '\\')
            .count()
            % 2
            == 1;
        if escaped {
            search_from = open + 2;
            continue;
        }

        let Some(close_relative) = source[open + 2..].find("]]") else {
            break;
        };
        let close = open + 2 + close_relative;
        let target = source[open + 2..close].trim();
        if target.is_empty()
            || target
                .chars()
                .any(|character| matches!(character, '[' | ']' | '\n' | '\r'))
        {
            search_from = open + 2;
            continue;
        }

        rendered.push_str(&source[copied_until..open]);
        rendered.push('[');
        rendered.push_str(
            &target
                .replace('\\', "\\\\")
                .replace('[', "\\[")
                .replace(']', "\\]"),
        );
        rendered.push_str("](cozywiki:");
        rendered.push_str(&utf8_percent_encode(target, NON_ALPHANUMERIC).to_string());
        rendered.push(')');
        copied_until = close + 2;
        search_from = copied_until;
    }

    if copied_until == 0 {
        return source.to_owned();
    }
    rendered.push_str(&source[copied_until..]);
    rendered
}

fn parse_attachment(source: &str) -> Option<Attachment> {
    let events: Vec<_> = Parser::new_ext(source, parser_options()).collect();
    if events.len() < 4
        || !matches!(events.first(), Some(Event::Start(Tag::Paragraph)))
        || !matches!(events.last(), Some(Event::End(TagEnd::Paragraph)))
    {
        return None;
    }
    let (destination, image, ending) = match &events[1] {
        Event::Start(Tag::Image { dest_url, .. }) => (dest_url.to_string(), true, TagEnd::Image),
        Event::Start(Tag::Link { dest_url, .. }) => (dest_url.to_string(), false, TagEnd::Link),
        _ => return None,
    };
    if !destination.starts_with("attachments/")
        || events[events.len() - 2] != Event::End(ending)
        || events[2..events.len() - 2]
            .iter()
            .any(|event| matches!(event, Event::End(TagEnd::Link | TagEnd::Image)))
    {
        return None;
    }
    let label = events[2..events.len() - 2]
        .iter()
        .filter_map(|event| match event {
            Event::Text(text) | Event::Code(text) => Some(text.as_ref()),
            _ => None,
        })
        .collect();
    Some(Attachment {
        destination,
        label,
        image,
        preview: None,
    })
}

fn load_preview(document: &Path, destination: &str) -> Result<image::Handle, String> {
    let file = files::read_attachment(document, destination).map_err(|error| error.to_string())?;
    decode_preview(file)
}

pub fn load_image_preview(path: &Path) -> Result<image::Handle, String> {
    let file = files::open_regular_file(path).map_err(|error| error.to_string())?;
    decode_preview(file)
}

fn decode_preview(file: File) -> Result<image::Handle, String> {
    let mut reader = ::image::ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = ::image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let pixels = reader
        .decode()
        .map_err(|error| error.to_string())?
        .to_rgba8();
    Ok(image::Handle::from_rgba(
        pixels.width(),
        pixels.height(),
        pixels.into_raw(),
    ))
}

fn parser_options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH
}

fn requires_source_view(source: &str) -> bool {
    let mut depth = 0usize;
    let mut covered = 0usize;
    for (event, range) in Parser::new_ext(source, parser_options()).into_offset_iter() {
        if depth == 0 && !matches!(event, Event::End(_)) {
            if range.start > covered && !source[covered..range.start].trim().is_empty() {
                return true;
            }
            covered = covered.max(range.end);
        }
        if matches!(
            event,
            Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Start(Tag::Image { .. })
                | Event::FootnoteReference(_)
                | Event::Start(Tag::FootnoteDefinition(_))
        ) {
            return true;
        }
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    !source[covered..].trim().is_empty()
}

pub struct InlineEditor {
    blocks: Vec<Block>,
    active: Option<usize>,
    content: text_editor::Content,
    source_content: Option<text_editor::Content>,
    document_path: Option<PathBuf>,
}

impl InlineEditor {
    pub fn new(source: &str) -> Self {
        Self {
            blocks: split_blocks(source),
            active: None,
            content: text_editor::Content::new(),
            source_content: None,
            document_path: None,
        }
    }

    pub fn set_source_view(&mut self, enabled: bool) {
        if enabled {
            if self.source_content.is_none() {
                self.source_content = Some(text_editor::Content::with_text(&self.markdown()));
            }
        } else if let Some(source) = self.source_content.take() {
            self.blocks = split_blocks(&source.text());
            self.active = None;
            self.load_previews();
        }
    }

    pub fn is_source_view(&self) -> bool {
        self.source_content.is_some()
    }

    pub fn set_document_path(&mut self, path: PathBuf) {
        self.document_path = Some(path);
        self.load_previews();
    }

    fn load_previews(&mut self) {
        if let Some(path) = &self.document_path {
            for block in &mut self.blocks {
                block.load_preview(path);
            }
        }
    }

    fn with_attachment(&self, markdown: &str) -> String {
        let mut source = self.markdown();
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        if !source.is_empty() {
            if !source.ends_with('\n') {
                source.push_str(newline);
            }
            if !(source.ends_with("\n\n") || source.ends_with("\r\n\r\n")) {
                source.push_str(newline);
            }
        }
        source.push_str(markdown);
        source.push_str(newline);
        source
    }

    pub fn can_append_attachment(&self) -> bool {
        split_blocks(&self.with_attachment("[file](attachments/file)"))
            .last()
            .is_some_and(|block| block.attachment.is_some())
    }

    pub fn append_attachment(&mut self, markdown: &str) -> Result<(), &'static str> {
        let source = self.with_attachment(markdown);
        let blocks = split_blocks(&source);
        if !blocks
            .last()
            .is_some_and(|block| block.attachment.is_some())
        {
            return Err("첨부 링크를 별도 블록으로 추가할 수 없습니다.");
        }
        self.blocks = blocks;
        self.active = None;
        if self.source_content.is_some() {
            self.source_content = Some(text_editor::Content::with_text(&source));
        }
        self.load_previews();
        Ok(())
    }

    pub fn markdown(&self) -> String {
        if let Some(source) = &self.source_content {
            return source.text();
        }
        let mut result = String::new();
        for (index, block) in self.blocks.iter().enumerate() {
            if self.active == Some(index) {
                result.push_str(&self.content.text());
            } else {
                result.push_str(&block.source);
            }
        }
        result
    }

    pub fn is_editing(&self) -> bool {
        self.active.is_some() && self.source_content.is_none()
    }

    pub fn format(&mut self, format: Format) -> Result<Task<Message>, &'static str> {
        if !self.is_editing() {
            return Err("먼저 문서의 블록을 선택해 편집해 주세요.");
        }

        let cursor = self.content.cursor();
        let mut start = cursor.position;
        let mut end = cursor.selection.unwrap_or(start);
        if (start.line, start.column) > (end.line, end.column) {
            std::mem::swap(&mut start, &mut end);
        }
        let source = self.content.text();
        let offset = |position: text_editor::Position| -> Option<usize> {
            let mut offset = 0;
            for index in 0..position.line {
                let line = self.content.line(index)?;
                offset += line.text.len() + line.ending.as_str().len();
            }
            let line = self.content.line(position.line)?;
            if position.column > line.text.len() || !line.text.is_char_boundary(position.column) {
                return None;
            }
            Some(offset + position.column)
        };
        let start_offset = offset(start).ok_or("편집 위치를 확인할 수 없습니다.")?;
        let end_offset = offset(end).ok_or("편집 위치를 확인할 수 없습니다.")?;

        let (replace_start, replace_end, replacement, selection_start, selection_end) = match format
        {
            Format::CodeBlock => {
                if end.line > start.line && end.column == 0 {
                    end.line -= 1;
                }
                let first = offset(text_editor::Position {
                    line: start.line,
                    column: 0,
                })
                .ok_or("편집 위치를 확인할 수 없습니다.")?;
                let last_line = self
                    .content
                    .line(end.line)
                    .ok_or("편집 위치를 확인할 수 없습니다.")?;
                let last = offset(text_editor::Position {
                    line: end.line,
                    column: last_line.text.len(),
                })
                .ok_or("편집 위치를 확인할 수 없습니다.")?;
                if Parser::new_ext(&source, parser_options())
                    .into_offset_iter()
                    .any(|(event, range)| {
                        matches!(event, Event::Start(Tag::CodeBlock(_)))
                            && first < range.end
                            && last >= range.start
                    })
                {
                    return Err("기존 코드 블록 안에는 코드 블록을 추가할 수 없습니다.");
                }
                let newline = self
                    .content
                    .lines()
                    .map(|line| line.ending.as_str())
                    .find(|ending| !ending.is_empty())
                    .unwrap_or("\n");
                let code = &source[first..last];
                let longest = code
                    .split(|character| character != '`')
                    .map(str::len)
                    .max()
                    .unwrap_or(0);
                let fence = "`".repeat((longest + 1).max(3));
                let prefix = format!("{fence}{newline}");
                let selection_start = start_offset + prefix.len();
                let selection_end = end_offset.min(last) + prefix.len();
                (
                    first,
                    last,
                    format!("{prefix}{code}{newline}{fence}"),
                    selection_start,
                    selection_end,
                )
            }
            Format::Heading1
            | Format::Heading2
            | Format::BulletList
            | Format::NumberedList
            | Format::Quote => {
                if end.line > start.line && end.column == 0 {
                    end.line -= 1;
                }
                let first = offset(text_editor::Position {
                    line: start.line,
                    column: 0,
                })
                .ok_or("편집 위치를 확인할 수 없습니다.")?;
                let last_line = self
                    .content
                    .line(end.line)
                    .ok_or("편집 위치를 확인할 수 없습니다.")?;
                let last = offset(text_editor::Position {
                    line: end.line,
                    column: last_line.text.len(),
                })
                .ok_or("편집 위치를 확인할 수 없습니다.")?;
                let mut replacement = String::new();
                let mut first_prefix_length = 0;
                let mut prefix_length = 0;
                for index in start.line..=end.line {
                    let line = self
                        .content
                        .line(index)
                        .ok_or("편집 위치를 확인할 수 없습니다.")?;
                    let prefix = match format {
                        Format::Heading1 => "# ".to_owned(),
                        Format::Heading2 => "## ".to_owned(),
                        Format::BulletList => "- ".to_owned(),
                        Format::NumberedList => format!("{}. ", index - start.line + 1),
                        Format::Quote => "> ".to_owned(),
                        _ => unreachable!(),
                    };
                    if index == start.line {
                        first_prefix_length = prefix.len();
                    }
                    prefix_length += prefix.len();
                    replacement.push_str(&prefix);
                    replacement.push_str(&line.text);
                    if index < end.line {
                        replacement.push_str(line.ending.as_str());
                    }
                }
                (
                    first,
                    last,
                    replacement,
                    start_offset + first_prefix_length,
                    end_offset + prefix_length,
                )
            }
            _ => {
                let selected = if start_offset == end_offset {
                    match format {
                        Format::InlineCode => "코드",
                        Format::Link => "링크 텍스트",
                        Format::WikiLink => "페이지",
                        _ => "텍스트",
                    }
                } else {
                    &source[start_offset..end_offset]
                };
                let selected = if matches!(format, Format::Link) {
                    selected
                        .replace('\\', "\\\\")
                        .replace('[', "\\[")
                        .replace(']', "\\]")
                } else {
                    selected.to_owned()
                };
                let (prefix, suffix) = match format {
                    Format::Bold => ("**".to_owned(), "**".to_owned()),
                    Format::Italic => ("*".to_owned(), "*".to_owned()),
                    Format::Strikethrough => ("~~".to_owned(), "~~".to_owned()),
                    Format::InlineCode => {
                        let longest = selected
                            .split(|character| character != '`')
                            .map(str::len)
                            .max()
                            .unwrap_or(0);
                        let fence = "`".repeat(longest + 1);
                        let padding = if selected.starts_with('`') || selected.ends_with('`') {
                            " "
                        } else {
                            ""
                        };
                        (format!("{fence}{padding}"), format!("{padding}{fence}"))
                    }
                    Format::Link => ("[".to_owned(), "](https://example.com)".to_owned()),
                    Format::WikiLink => ("[[".to_owned(), "]]".to_owned()),
                    _ => unreachable!(),
                };
                let selected_start = start_offset + prefix.len();
                let selected_end = selected_start + selected.len();
                (
                    start_offset,
                    end_offset,
                    format!("{prefix}{selected}{suffix}"),
                    selected_start,
                    selected_end,
                )
            }
        };
        let mut result = source;
        result.replace_range(replace_start..replace_end, &replacement);
        let mut content = text_editor::Content::with_text(&result);
        let position_at = |offset: usize| -> Option<text_editor::Position> {
            let mut remaining = offset;
            for (index, line) in content.lines().enumerate() {
                if remaining <= line.text.len() {
                    return Some(text_editor::Position {
                        line: index,
                        column: remaining,
                    });
                }
                remaining = remaining.checked_sub(line.text.len() + line.ending.as_str().len())?;
            }
            None
        };
        let selection = position_at(selection_start).ok_or("편집 위치를 확인할 수 없습니다.")?;
        let position = position_at(selection_end).ok_or("편집 위치를 확인할 수 없습니다.")?;
        content.move_to(text_editor::Cursor {
            position,
            selection: (selection_start != selection_end).then_some(selection),
        });
        self.content = content;
        Ok(iced::widget::operation::focus("inline-markdown-editor"))
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Edit(action) => {
                if self.active.is_some() {
                    self.content.perform(action);
                }
            }
            Message::SourceEdit(action) => {
                if let Some(source) = &mut self.source_content {
                    source.perform(action);
                }
            }
            Message::Finish => {
                self.blocks = split_blocks(&self.markdown());
                self.active = None;
                self.load_previews();
            }
            Message::Select(index) => {
                if index >= self.blocks.len() || self.active == Some(index) {
                    return Task::none();
                }
                let mut offset = 0;
                for (i, block) in self.blocks.iter().enumerate().take(index) {
                    offset += if self.active == Some(i) {
                        self.content.text().len()
                    } else {
                        block.source.len()
                    };
                }
                self.blocks = split_blocks(&self.markdown());
                self.load_previews();
                let mut position = 0;
                let mut selected = self.blocks.len() - 1;
                for (i, block) in self.blocks.iter().enumerate() {
                    let end = position + block.source.len();
                    if offset < end || (offset == position && block.source.is_empty()) {
                        selected = i;
                        break;
                    }
                    position = end;
                }
                self.content = text_editor::Content::with_text(&self.blocks[selected].source);
                self.active = Some(selected);
                return iced::widget::operation::focus("inline-markdown-editor");
            }
            Message::SaveAttachment(_)
            | Message::OpenAttachment(_)
            | Message::OpenUrl(_)
            | Message::OpenWikiLink(_)
            | Message::TextSelection(_)
            | Message::CopySelection => {}
            Message::CopySourceSelection => {
                return self
                    .source_content
                    .as_ref()
                    .and_then(text_editor::Content::selection)
                    .map(iced::clipboard::write)
                    .unwrap_or_else(Task::none);
            }
        }
        Task::none()
    }

    pub fn view(
        &self,
        reading_mode: bool,
        has_selection: bool,
        selection_range: Option<(usize, usize)>,
        selection_dragging: bool,
        selection_auto_scroll_speed: f32,
        font_scale: f32,
    ) -> Element<'_, Message> {
        if !reading_mode && let Some(source) = &self.source_content {
            return container(copy_context_menu(
                text_editor(source)
                    .id("markdown-source-editor")
                    .on_action(Message::SourceEdit)
                    .font(Font::MONOSPACE)
                    .size(14.0 * font_scale)
                    .padding(12)
                    .height(Length::Fill),
                source.selection().is_some(),
                Message::CopySourceSelection,
            ))
            .padding([16, 24])
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
        }

        let selection_context = selectable_text::SelectionContext::new(
            selection_range,
            selection_dragging,
            selection_auto_scroll_speed,
        );
        let markdown_settings = scaled_markdown_settings(Theme::Dark, font_scale);
        let mut document = column![].spacing(8).padding([32, 40]).width(Length::Fill);
        for (index, block) in self.blocks.iter().enumerate() {
            if self.active == Some(index) && !reading_mode {
                let height =
                    ((self.content.line_count().clamp(2, 20) as f32 * 25.0) + 32.0) * font_scale;
                let editor = text_editor(&self.content)
                    .id("inline-markdown-editor")
                    .on_action(Message::Edit)
                    .placeholder("마크다운을 입력하세요")
                    .font(Font::with_name("Malgun Gothic"))
                    .size(16.0 * font_scale)
                    .padding(8)
                    .height(height);
                let finish = tooltip(
                    button(text("완료 · Esc").size(12))
                        .on_press(Message::Finish)
                        .padding([4, 8])
                        .style(|_, status| crate::chrome_button_style(status, false)),
                    text("라이브 프리뷰로 돌아가기").size(12),
                    tooltip::Position::Bottom,
                )
                .gap(4)
                .style(container::rounded_box);
                document = document.push(
                    column![
                        row![space::horizontal(), finish],
                        container(editor)
                            .width(Length::Fill)
                            .padding(4)
                            .style(|_| container::background(color!(0x252526)))
                    ]
                    .spacing(2),
                );
            } else {
                if let Some(attachment) = &block.attachment {
                    let mut preview = column![].spacing(8);
                    if attachment.image {
                        match &attachment.preview {
                            Some(Ok(handle)) => {
                                preview = preview.push(
                                    container(
                                        image(handle.clone())
                                            .width(Length::Shrink)
                                            .height(Length::Shrink),
                                    )
                                    .max_width(600)
                                    .max_height(400),
                                );
                            }
                            Some(Err(error)) => {
                                preview = preview
                                    .push(text(format!("이미지 미리보기 실패: {error}")).size(14));
                            }
                            None => {
                                preview = preview
                                    .push(text("이미지 미리보기를 사용할 수 없습니다.").size(14));
                            }
                        }
                    }
                    let mut actions = row![
                        container(
                            tooltip(
                                button(text(&attachment.label).size(14).color(color!(0x4fc1ff)),)
                                    .padding([4, 0])
                                    .style(button::text)
                                    .on_press(Message::OpenAttachment(
                                        attachment.destination.clone()
                                    )),
                                text("기본 앱에서 열기").size(12),
                                tooltip::Position::Bottom,
                            )
                            .gap(4)
                            .style(container::rounded_box)
                        )
                        .width(Length::Fill),
                        attachment_button(
                            codicon::save_as(),
                            "다른 이름으로 저장",
                            Message::SaveAttachment(attachment.destination.clone()),
                        ),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center);
                    if !reading_mode {
                        actions = actions.push(attachment_button(
                            codicon::edit(),
                            "원문 편집",
                            Message::Select(index),
                        ));
                    }
                    preview = preview.push(actions);
                    document =
                        document.push(container(preview).width(Length::Fill).padding([8, 12]));
                    continue;
                }
                let rendered: Element<'_, Message> = if block.rendered.is_empty() {
                    let label = if block.source.trim().is_empty() {
                        "빈 문서 — 여기를 눌러 입력하세요"
                    } else {
                        &block.source
                    };
                    if reading_mode {
                        selectable_plain(
                            label.to_owned(),
                            16.0 * font_scale,
                            selection_context.clone(),
                        )
                    } else {
                        text(label).size(16.0 * font_scale).into()
                    }
                } else if reading_mode {
                    markdown::view_with(
                        &block.rendered,
                        markdown_settings,
                        &ReadingViewer {
                            selection: selection_context.clone(),
                        },
                    )
                } else {
                    markdown::view(&block.rendered, markdown_settings).map(move |url| {
                        url.strip_prefix("cozywiki:")
                            .map(|target| Message::OpenWikiLink(target.to_owned()))
                            .unwrap_or_else(|| {
                                if reading_mode {
                                    Message::OpenUrl(url)
                                } else {
                                    Message::Select(index)
                                }
                            })
                    })
                };
                let rendered = container(rendered).width(Length::Fill).padding([8, 12]);
                document = if reading_mode {
                    document.push(reading_context_menu(rendered, has_selection))
                } else {
                    document.push(mouse_area(rendered).on_press(Message::Select(index)))
                };
            }
        }
        let document = container(document)
            .width(Length::Fill)
            .max_width(900)
            .center_x(Length::Fill);
        scrollable(document)
            .id("reading-document-scroll")
            .height(Length::Fill)
            .into()
    }
}

fn reading_context_menu<'a>(
    underlay: impl Into<Element<'a, Message>>,
    has_selection: bool,
) -> Element<'a, Message> {
    copy_context_menu(underlay, has_selection, Message::CopySelection)
}

fn copy_context_menu<'a>(
    underlay: impl Into<Element<'a, Message>>,
    has_selection: bool,
    copy_message: Message,
) -> Element<'a, Message> {
    ContextMenu::new(underlay, move || {
        container(
            button(text("복사").size(13))
                .on_press_maybe(has_selection.then(|| copy_message.clone()))
                .width(Length::Fill)
                .padding([6, 12])
                .style(|_, status| crate::chrome_button_style(status, false)),
        )
        .width(Length::Fixed(120.0))
        .padding(4)
        .style(|_| container::background(color!(0x252526)))
        .into()
    })
    .into()
}

fn attachment_button(
    icon: iced::widget::Text<'static>,
    label: &'static str,
    message: Message,
) -> Element<'static, Message> {
    tooltip(
        button(icon.size(16))
            .on_press(message)
            .padding(4)
            .style(|_, status| crate::chrome_button_style(status, false)),
        text(label).size(12),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .style(container::rounded_box)
    .into()
}

fn split_blocks(source: &str) -> Vec<Block> {
    let mut starts = vec![0];
    let mut depth = 0usize;
    for (event, range) in Parser::new_ext(source, parser_options()).into_offset_iter() {
        if depth == 0 && !matches!(event, Event::End(_)) && range.start > *starts.last().unwrap() {
            starts.push(range.start);
        }
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, start)| {
            let end = starts.get(index + 1).copied().unwrap_or(source.len());
            Block::new(source[*start..end].to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn syntax_highlighting_preserves_code_and_colors_rust_tokens() {
        let code = "fn main() {\n    println!(\"hello\");\n}\n";
        let source = format!("```rust\n{code}```");
        let (parsed_code, lines) = markdown::parse(&source)
            .find_map(|item| match item {
                markdown::Item::CodeBlock { code, lines, .. } => Some((code, lines)),
                _ => None,
            })
            .unwrap();
        let spans = highlighted_code_spans(
            &parsed_code,
            &lines,
            markdown::Settings::from(Theme::Dark).style,
            Font::MONOSPACE,
        )
        .unwrap();
        let rendered = spans
            .iter()
            .map(|span| span.text.as_ref())
            .collect::<String>();

        assert_eq!(rendered, parsed_code);
        assert!(spans.iter().any(|span| span.color.is_some()));
    }

    #[test]
    fn markdown_font_scale_updates_body_headings_and_code() {
        let settings = scaled_markdown_settings(Theme::Dark, 1.5);

        assert_eq!(settings.text_size.0, 24.0);
        assert_eq!(settings.h1_size.0, 48.0);
        assert_eq!(settings.code_size.0, 18.0);
    }

    fn select_range(editor: &mut InlineEditor, start: (usize, usize), end: (usize, usize)) {
        editor.content.move_to(text_editor::Cursor {
            position: text_editor::Position {
                line: end.0,
                column: end.1,
            },
            selection: Some(text_editor::Position {
                line: start.0,
                column: start.1,
            }),
        });
    }

    #[test]
    fn formatting_wraps_selected_unicode_and_keeps_other_blocks_unchanged() {
        let mut editor = InlineEditor::new("안녕 세상\r\n\r\n다음\r\n");
        assert!(editor.format(Format::Bold).is_err());
        let _ = editor.update(Message::Select(0));
        select_range(&mut editor, (0, 7), (0, 13));
        let _ = editor.format(Format::Bold).unwrap();
        assert_eq!(editor.markdown(), "안녕 **세상**\r\n\r\n다음\r\n");
        assert_eq!(editor.content.selection().as_deref(), Some("세상"));
        let _ = editor.update(Message::Finish);
        assert_eq!(editor.markdown(), "안녕 **세상**\r\n\r\n다음\r\n");
    }

    #[test]
    fn formatting_selected_lines_preserves_crlf_and_excludes_endpoint_line() {
        let mut editor = InlineEditor::new("첫줄\r\n둘째\r\n셋째\r\n");
        let _ = editor.update(Message::Select(0));
        select_range(&mut editor, (2, 0), (0, 3));
        let _ = editor.format(Format::NumberedList).unwrap();
        assert_eq!(editor.markdown(), "1. 첫줄\r\n2. 둘째\r\n셋째\r\n");
        assert_eq!(editor.content.selection().as_deref(), Some("줄\n2. 둘째\n"));
    }

    #[test]
    fn formatting_inserts_selected_placeholder_and_escapes_link_text() {
        let mut editor = InlineEditor::new("");
        let _ = editor.update(Message::Select(0));
        let _ = editor.format(Format::Link).unwrap();
        assert_eq!(editor.markdown(), "[링크 텍스트](https://example.com)");
        assert_eq!(editor.content.selection().as_deref(), Some("링크 텍스트"));
        editor.content = text_editor::Content::with_text("a [한글] b");
        select_range(&mut editor, (0, 2), (0, 10));
        let _ = editor.format(Format::Link).unwrap();
        assert_eq!(editor.markdown(), r"a [\[한글\]](https://example.com) b");
    }

    #[test]
    fn formatting_inserts_wikilinks_for_placeholders_and_selected_page_names() {
        let mut empty = InlineEditor::new("");
        let _ = empty.update(Message::Select(0));
        let _ = empty.format(Format::WikiLink).unwrap();
        assert_eq!(empty.markdown(), "[[페이지]]");
        assert_eq!(empty.content.selection().as_deref(), Some("페이지"));

        let mut selected = InlineEditor::new("Page Title");
        let _ = selected.update(Message::Select(0));
        select_range(&mut selected, (0, 0), (0, 10));
        let _ = selected.format(Format::WikiLink).unwrap();
        assert_eq!(selected.markdown(), "[[Page Title]]");
        assert_eq!(selected.content.selection().as_deref(), Some("Page Title"));
    }

    #[test]
    fn inline_code_uses_fence_longer_than_selected_backticks() {
        let mut editor = InlineEditor::new("`value`");
        let _ = editor.update(Message::Select(0));
        select_range(&mut editor, (0, 0), (0, 7));
        let _ = editor.format(Format::InlineCode).unwrap();
        assert_eq!(editor.markdown(), "`` `value` ``");
    }

    #[test]
    fn code_block_wraps_selected_lines_and_preserves_line_endings() {
        let mut editor = InlineEditor::new("첫줄\r\n둘째\r\n셋째\r\n");
        let _ = editor.update(Message::Select(0));
        select_range(&mut editor, (2, 0), (0, 3));
        let _ = editor.format(Format::CodeBlock).unwrap();
        assert_eq!(editor.markdown(), "```\r\n첫줄\r\n둘째\r\n```\r\n셋째\r\n");
        assert_eq!(editor.content.selection().as_deref(), Some("줄\n둘째"));
        let _ = editor.update(Message::Finish);
        assert!(
            Parser::new(&editor.markdown())
                .any(|event| matches!(event, Event::Start(Tag::CodeBlock(_))))
        );
    }

    #[test]
    fn code_block_allows_typing_in_empty_line() {
        let mut editor = InlineEditor::new("");
        let _ = editor.update(Message::Select(0));
        let _ = editor.format(Format::CodeBlock).unwrap();
        assert!(editor.content.selection().is_none());
        editor
            .content
            .perform(text_editor::Action::Edit(text_editor::Edit::Insert('A')));
        assert_eq!(editor.markdown(), "```\nA\n```");
    }

    #[test]
    fn code_block_uses_longer_fence_and_rejects_nesting() {
        let mut editor = InlineEditor::new("text ``` more");
        let _ = editor.update(Message::Select(0));
        let _ = editor.format(Format::CodeBlock).unwrap();
        assert_eq!(editor.markdown(), "````\ntext ``` more\n````");
        let original = editor.markdown();
        let _ = editor.update(Message::Finish);
        let _ = editor.update(Message::Select(0));
        assert!(editor.format(Format::CodeBlock).is_err());
        assert_eq!(editor.markdown(), original);
    }

    #[test]
    fn line_prefix_keeps_caret_after_marker_when_nothing_is_selected() {
        let mut editor = InlineEditor::new("");
        let _ = editor.update(Message::Select(0));
        let _ = editor.format(Format::Heading1).unwrap();
        assert!(editor.content.selection().is_none());
        editor
            .content
            .perform(text_editor::Action::Edit(text_editor::Edit::Insert('A')));
        assert_eq!(editor.markdown(), "# A");
    }

    #[test]
    fn splitting_preserves_source_including_unsupported_markdown() {
        for source in [
            "",
            "# 제목\r\n\r\n한글 **문단**\r\n",
            "```rust\nlet a = 1;\n\nlet b = 2;\n```\n\n끝",
            "[참조]: https://example.com\n\n[링크][참조]\n\n<!-- 주석 -->\n",
            "| a | b |\n| --- | --- |\n| 1 | 2 |\n\n- 항목\n",
        ] {
            let editor = InlineEditor::new(source);
            assert_eq!(editor.markdown(), source);
            assert!(!editor.blocks.is_empty());
        }
    }

    #[test]
    fn editing_one_block_preserves_other_blocks_and_line_endings() {
        let source = "# 제목\r\n\r\n첫 문단\r\n\r\n마지막 문단\r\n";
        let mut editor = InlineEditor::new(source);
        assert_eq!(editor.blocks.len(), 3);
        let _ = editor.update(Message::Select(1));
        editor.content = text_editor::Content::with_text("바뀐 문단\r\n\r\n");
        assert_eq!(
            editor.markdown(),
            "# 제목\r\n\r\n바뀐 문단\r\n\r\n마지막 문단\r\n"
        );
        let _ = editor.update(Message::Finish);
        assert_eq!(
            editor.markdown(),
            "# 제목\r\n\r\n바뀐 문단\r\n\r\n마지막 문단\r\n"
        );
    }

    #[test]
    fn selecting_after_a_split_targets_the_original_next_block() {
        let mut editor = InlineEditor::new("첫째\n\n둘째\n");
        let _ = editor.update(Message::Select(0));
        editor.content = text_editor::Content::with_text("첫째\n\n추가\n\n");
        let _ = editor.update(Message::Select(1));
        assert_eq!(editor.content.text(), "둘째\n");
        assert_eq!(editor.markdown(), "첫째\n\n추가\n\n둘째\n");
    }

    #[test]
    fn selecting_without_editing_preserves_original_bytes() {
        for source in ["끝", "# 제목\r\n\r\n본문\r\n", "a\n\nb", "\r\n"] {
            let mut editor = InlineEditor::new(source);
            for index in 0..editor.blocks.len() {
                let _ = editor.update(Message::Select(index));
                assert_eq!(editor.markdown(), source);
                let _ = editor.update(Message::Finish);
                assert_eq!(editor.markdown(), source);
            }
        }
    }

    #[test]
    fn selecting_after_a_merge_preserves_and_targets_merged_block() {
        let mut editor = InlineEditor::new("첫째\n\n둘째\n");
        let _ = editor.update(Message::Select(0));
        editor.content = text_editor::Content::with_text("첫째 ");
        let _ = editor.update(Message::Select(1));
        assert_eq!(editor.content.text(), "첫째 둘째\n");
        assert_eq!(editor.markdown(), "첫째 둘째\n");
    }

    #[test]
    fn unsupported_content_is_shown_as_source() {
        for source in [
            "앞 <span>내용</span> 뒤",
            "앞 ![설명](image.png) 뒤",
            "[참조]: https://example.com\n\n일반 문단",
        ] {
            assert!(Block::new(source.into()).rendered.is_empty(), "{source}");
        }
        assert!(!Block::new("# 제목\n".into()).rendered.is_empty());
    }

    #[test]
    fn wikilinks_render_as_links_without_changing_code_or_source() {
        let source = "Read [[folder/Page One]] and `[[inline]]`.\n\n```md\n[[fenced]]\n```\n\n[already [[linked]]](https://example.com)";
        let rendered = render_wiki_links(source);
        assert!(
            rendered.contains("[folder/Page One](cozywiki:folder%2FPage%20One)"),
            "{rendered:?}"
        );
        assert!(rendered.contains("`[[inline]]`"));
        assert!(rendered.contains("```md\n[[fenced]]\n```"));
        assert!(rendered.contains("[already [[linked]]](https://example.com)"));
        let links: Vec<_> = Parser::new_ext(&rendered, parser_options())
            .filter_map(|event| match event {
                Event::Start(Tag::Link { dest_url, .. }) => Some(dest_url.to_string()),
                _ => None,
            })
            .collect();
        assert!(links.contains(&"cozywiki:folder%2FPage%20One".to_owned()));

        let editor = InlineEditor::new(source);
        assert_eq!(editor.markdown(), source);
    }

    #[test]
    fn appending_preserves_active_edits_and_rejects_unclosed_blocks() {
        let mut editor = InlineEditor::new("one\r\n\r\ntwo\r\n");
        let _ = editor.update(Message::Select(0));
        editor.content = text_editor::Content::with_text("edited\r\n\r\n");
        assert!(editor.can_append_attachment());
        editor
            .append_attachment("[file](attachments/file%2Etxt)")
            .unwrap();
        assert_eq!(
            editor.markdown(),
            "edited\r\n\r\ntwo\r\n\r\n[file](attachments/file%2Etxt)\r\n"
        );
        assert_eq!(
            editor
                .blocks
                .last()
                .unwrap()
                .attachment
                .as_ref()
                .unwrap()
                .label,
            "file"
        );

        let mut unclosed = InlineEditor::new("```rust\ncode\n");
        assert!(!unclosed.can_append_attachment());
        assert!(
            unclosed
                .append_attachment("[file](attachments/file)")
                .is_err()
        );
        assert_eq!(unclosed.markdown(), "```rust\ncode\n");
    }

    #[test]
    fn previews_load_after_reopening_and_report_missing_or_invalid_images() {
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("note.md");
        let source = dir.path().join("source.png");
        ::image::RgbaImage::from_pixel(2, 1, ::image::Rgba([1, 2, 3, 255]))
            .save(&source)
            .unwrap();
        let markdown = files::copy_attachment(&document, &source).unwrap();
        let mut editor = InlineEditor::new(&markdown);
        editor.set_document_path(document.clone());
        assert!(matches!(
            editor.blocks[0].attachment.as_ref().unwrap().preview,
            Some(Ok(_))
        ));
        let path = dir.path().join("attachments").join("source.png");
        fs::write(&path, "invalid image").unwrap();
        editor.set_document_path(document.clone());
        assert!(matches!(
            editor.blocks[0].attachment.as_ref().unwrap().preview,
            Some(Err(_))
        ));
        fs::remove_file(path).unwrap();
        editor.set_document_path(document);
        assert!(matches!(
            editor.blocks[0].attachment.as_ref().unwrap().preview,
            Some(Err(_))
        ));
        assert_eq!(editor.markdown(), markdown);
        assert!(parse_attachment("before ![x](attachments/source.png) after").is_none());
    }

    #[test]
    fn generated_attachment_with_markdown_metacharacters_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("note.md");
        let source = dir.path().join("한글 # [a] _x_.txt");
        fs::write(&source, "content").unwrap();
        let markdown = files::copy_attachment(&document, &source).unwrap();
        let attachment = parse_attachment(&markdown).unwrap();
        assert_eq!(attachment.label, "한글 # [a] _x_.txt");
        assert_eq!(
            fs::read(files::attachment_path(&document, &attachment.destination).unwrap()).unwrap(),
            b"content"
        );
        let mut editor = InlineEditor::new("");
        editor.set_document_path(document);
        editor.append_attachment(&markdown).unwrap();
        assert_eq!(
            editor.blocks[0].attachment.as_ref().unwrap().label,
            "한글 # [a] _x_.txt"
        );
    }
}
