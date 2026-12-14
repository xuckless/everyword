//! Desktop commands and the Parallax file chooser workflow.
use super::*;
use parallax::gpui::{Menu, MenuItem, PathFilter};
use parallax_system as native;

pub(super) fn install(cx: &mut App) {
    use MenuItem::Separator;
    native::init(cx);
    let mut menus = vec![
        Menu::new("File").items([
            MenuItem::action("New Document", NewDocument),
            MenuItem::action("Open a Copy…", OpenDocumentCopy),
            Separator,
            MenuItem::action("Save to Vault", SaveDocument),
            MenuItem::action("Export Document…", ExportDocument),
            MenuItem::action("Export Plain Text…", ExportText),
            MenuItem::action("Export Markdown…", ExportMarkdown),
            MenuItem::action("Export Web Page…", ExportHtml),
            MenuItem::action("Export PDF…", ExportPdf),
            MenuItem::action("Export Word Document…", ExportDocx),
            Separator,
            MenuItem::action("Import PDF…", ImportPdf),
            MenuItem::action("Import Word Document…", ImportDocx),
            MenuItem::action("Import Pages Document…", ImportPages),
            MenuItem::action("Import Web Page (HTML)…", ImportHtml),
            MenuItem::action("Insert Image from File…", ImportImageFile),
            MenuItem::action("Show Document Vault", ShowVault),
        ]),
        Menu::new("Edit").items([
            MenuItem::action("Undo", Undo),
            MenuItem::action("Redo", Redo),
            Separator,
            MenuItem::action("Cut", CutSelection),
            MenuItem::action("Copy", CopySelection),
            MenuItem::action("Paste", PasteClipboard),
            MenuItem::action("Select All", SelectAll),
            Separator,
            MenuItem::action("Find & Replace…", Find),
            MenuItem::action("Find Next", FindNext),
            MenuItem::action("Find Previous", FindPrevious),
        ]),
        Menu::new("Format").items([
            MenuItem::action("Bold", ToggleBold),
            MenuItem::action("Italic", ToggleItalic),
            MenuItem::action("Underline", ToggleUnderline),
            MenuItem::action("Strikethrough", ToggleStrikethrough),
            MenuItem::action("Inline Code", ToggleInlineCode),
            Separator,
            MenuItem::action("Body", ApplyBody),
            MenuItem::action("Heading 1", ApplyHeading1),
            MenuItem::action("Heading 2", ApplyHeading2),
            MenuItem::action("Heading 3", ApplyHeading3),
        ]),
        Menu::new("View").items([
            MenuItem::action("Toggle Inspector", ToggleInspector),
            MenuItem::action("Toggle Full Screen", FullScreen),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", MinimizeWindow),
            MenuItem::action("Zoom Window", ZoomWindow),
        ]),
    ];
    if cfg!(target_os = "macos") {
        menus.insert(
            0,
            Menu::new("everyword").items([MenuItem::action("Quit everyword", QuitEditor)]),
        );
    }
    native::set_app_menus(cx, menus);
    cx.on_action(|_: &NewDocument, cx| {
        let mut doc = Document::new(
            "",
            "Untitled Document",
            everyword_core::StyleSet::default_presets(),
        );
        if doc.push_paragraph("body", "").is_ok() {
            open_working_copy(doc, Vault::default_root().and_then(|root| Vault::open(root).ok()), cx);
        }
    });
    cx.on_action(|_: &QuitEditor, cx| {
        // Quit flushes every open document first; a failed save blocks the quit with the same
        // explanation window close gives, instead of vanishing into a log line.
        let shells: Vec<_> = cx
            .try_global::<ShellRegistry>()
            .map(|r| r.0.iter().filter_map(|w| w.upgrade()).collect())
            .unwrap_or_default();
        let mut failure: Option<String> = None;
        for shell in &shells {
            shell.update(cx, |this, cx| {
                if this.vault.is_none() {
                    return;
                }
                if !matches!(this.save_state, SaveState::Saved { .. }) {
                    this.flush_save(cx);
                }
                if let SaveState::Failed { reason, .. } = &this.save_state {
                    failure = Some(reason.clone());
                }
            });
            if failure.is_some() {
                break;
            }
        }
        match failure {
            Some(reason) => {
                if let Some(window) = cx.windows().first() {
                    let _ = window.update(cx, |_, window, cx| {
                        show_error(
                            "Couldn’t save before quitting",
                            format!("{reason}. Use File → Export Document to save a copy."),
                            window,
                            cx,
                        );
                    });
                }
            }
            None => cx.quit(),
        }
    });
}

pub(super) fn show_error(title: &'static str, message: String, window: &mut Window, cx: &mut App) {
    native::alert(
        window,
        cx,
        native::Alert::new(title)
            .message(message)
            .button(native::AlertButton::new("OK")),
    )
    .detach();
}

fn document_filter() -> PathFilter {
    PathFilter::new("everyword document").extensions(["json"])
}

fn open_working_copy(mut document: Document, vault: Option<Vault>, cx: &mut App) {
    document.id = uuid::Uuid::new_v4().to_string();
    // A working copy is new to the vault: save it as soon as it opens.
    open_document_window(document, vault, None, |editor, _, cx| editor.mark_dirty(cx), cx);
}

pub(super) fn pick_document(vault: Option<Vault>, window: &mut Window, cx: &mut App) {
    let dialog = native::pick_files(
        window,
        cx,
        native::FilePick::new().filter(document_filter()),
    );
    window
        .spawn(cx, async move |cx| {
            let result = async {
                let Some(file) = dialog.await.map_err(|e| e.to_string())?.into_iter().next() else {
                    return Ok(None);
                };
                let bytes = cx
                    .update(|_, cx| file.read(cx))
                    .map_err(|e| e.to_string())?
                    .await
                    .map_err(|e| e.to_string())?;
                let doc = cx
                    .background_spawn(async move { Vault::decode_document(&bytes) })
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Some(doc))
            }
            .await;
            let _ = cx.update(|window, cx| match result {
                Ok(Some(doc)) => open_working_copy(doc, vault, cx),
                Ok(None) => {}
                Err(error) => show_error("Couldn’t open document", error, window, cx),
            });
        })
        .detach();
}

/// What a File ▸ Export command writes: the lossless everyword document, or a rendered format.
pub(super) enum Export {
    Document,
    Rendered(everyword_core::ExportFormat),
    Binary(BinaryExport),
}

/// Binary export formats whose bytes come from the pure interop codecs.
#[derive(Clone, Copy)]
pub(super) enum BinaryExport {
    Pdf,
    Docx,
}

impl BinaryExport {
    fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Docx => "docx",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF document",
            Self::Docx => "Word document",
        }
    }
    fn bytes(self, doc: &Document) -> Vec<u8> {
        match self {
            Self::Pdf => everyword_core::export_pdf(doc),
            Self::Docx => everyword_core::export_docx(doc),
        }
    }
}

/// Import formats (File ▸ Import): each decodes in the background through its pure codec.
#[derive(Clone, Copy)]
pub(super) enum ImportKind {
    Pdf,
    Docx,
    Pages,
    Html,
}

impl ImportKind {
    fn filter(self) -> PathFilter {
        match self {
            Self::Pdf => PathFilter::new("PDF document").extensions(["pdf"]),
            Self::Docx => PathFilter::new("Word document").extensions(["docx"]),
            Self::Pages => PathFilter::new("Pages document").extensions(["pages"]),
            Self::Html => PathFilter::new("Web page").extensions(["html", "htm"]),
        }
    }
    fn decode(self, bytes: &[u8]) -> Result<Document, String> {
        let id = uuid::Uuid::new_v4().to_string();
        match self {
            Self::Pdf => everyword_core::import_pdf(bytes, id),
            Self::Docx => everyword_core::import_docx(bytes, id),
            Self::Pages => everyword_core::import_pages(bytes, id),
            Self::Html => {
                let text = String::from_utf8_lossy(bytes);
                everyword_core::import_html(&text, id)
            }
        }
        .map_err(|e| e.to_string())
    }
}

/// File ▸ Import…: pick a file, decode it off the UI thread, open it as a working copy.
pub(super) fn pick_import(vault: Option<Vault>, kind: ImportKind, window: &mut Window, cx: &mut App) {
    let dialog = native::pick_files(window, cx, native::FilePick::new().filter(kind.filter()));
    window
        .spawn(cx, async move |cx| {
            let result = async {
                let Some(file) = dialog.await.map_err(|e| e.to_string())?.into_iter().next() else {
                    return Ok(None);
                };
                let bytes = cx
                    .update(|_, cx| file.read(cx))
                    .map_err(|e| e.to_string())?
                    .await
                    .map_err(|e| e.to_string())?;
                cx.background_spawn(async move { kind.decode(&bytes) })
                    .await
                    .map(Some)
            }
            .await;
            let _ = cx.update(|window, cx| match result {
                Ok(Some(doc)) => open_working_copy(doc, vault, cx),
                Ok(None) => {}
                Err(error) => show_error("Couldn’t import document", error, window, cx),
            });
        })
        .detach();
}

impl EditorShell {
    /// File ▸ Insert Image from File…: pick a real image, sniff its size, stage it in the
    /// figure sheet (crop / fit / next-page rules apply exactly as to built-in figures).
    pub(super) fn pick_image_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = native::pick_files(
            window,
            cx,
            native::FilePick::new()
                .filter(PathFilter::new("Image").extensions(["png", "jpg", "jpeg", "gif", "bmp", "webp"])),
        );
        let weak = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let result = async {
                    let Some(file) = dialog.await.map_err(|e| e.to_string())?.into_iter().next() else {
                        return Ok(None);
                    };
                    let asset_id = file.name.clone();
                    let bytes = cx
                        .update(|_, cx| file.read(cx))
                        .map_err(|e| e.to_string())?
                        .await
                        .map_err(|e| e.to_string())?;
                    match everyword_core::sniff_image(&bytes) {
                        Some((intrinsic, format)) => Ok(Some((bytes, intrinsic, format, asset_id))),
                        None => Err("That file is not a recognised image (PNG, JPEG, GIF, BMP, or WebP)".to_string()),
                    }
                }
                .await;
                let _ = cx.update(|window, cx| match result {
                    Ok(Some((bytes, intrinsic, format, asset_id))) => {
                        if let Some(shell) = weak.upgrade() {
                            shell.update(cx, |this, cx| {
                                let budget = this.doc_layout.remaining_page_space_pt(this.sel_head, &this.document);
                                let name = format!("Imported image ({}x{})", intrinsic.width_px, intrinsic.height_px);
                                this.dispatch_image_staging(
                                    everyword_core::ImageStagingEvent::OpenExternal {
                                        caption: name,
                                        intrinsic,
                                        budget,
                                        asset_bytes: bytes,
                                        asset_format: format.to_string(),
                                        asset_id,
                                    },
                                    window,
                                    cx,
                                );
                            });
                        }
                    }
                    Ok(None) => {}
                    Err(error) => show_error("Couldn’t insert image", error, window, cx),
                });
            })
            .detach();
    }
}

impl EditorShell {
    pub(super) fn export(&self, export: Export, window: &mut Window, cx: &mut Context<Self>) {
        let title = export_stem(&self.document.title);
        let file = match export {
            Export::Document => match Vault::document_bytes(&self.document) {
                Ok(bytes) => native::SaveFile::new(format!("{title}.ewd.json"), bytes)
                    .filter(document_filter()),
                Err(error) => {
                    return show_error("Couldn’t export document", error.to_string(), window, cx);
                }
            },
            Export::Rendered(format) => {
                let ext = format.extension();
                native::SaveFile::new(format!("{title}.{ext}"), format.render(&self.document).into_bytes())
                    .filter(PathFilter::new(format.label()).extensions([ext]))
            }
            Export::Binary(format) => {
                let ext = format.extension();
                native::SaveFile::new(format!("{title}.{ext}"), format.bytes(&self.document))
                    .filter(PathFilter::new(format.label()).extensions([ext]))
            }
        };
        let dialog = native::save_file(window, cx, file);
        window
            .spawn(cx, async move |cx| {
                if let Err(error) = dialog.await {
                    let _ = cx.update(|window, cx| {
                        show_error("Couldn’t export document", error.to_string(), window, cx)
                    });
                }
            })
            .detach();
    }
}

/// A document title as a filesystem-safe filename stem: separators, reserved characters and
/// controls become dashes, surrounding space/dashes go, and an empty result is "Untitled".
fn export_stem(title: &str) -> String {
    // Runs of unsafe characters become one dash ("a/:" → "a-"), never a row of them.
    let mut sanitized = String::with_capacity(title.len());
    let mut after_dash = false;
    for c in title.chars() {
        if c.is_control() || r#"\/:*?"<>|"#.contains(c) {
            if !after_dash {
                sanitized.push('-');
                after_dash = true;
            }
        } else {
            sanitized.push(c);
            after_dash = c == '-';
        }
    }
    let trimmed = sanitized.trim().trim_matches('-').trim();
    if trimmed.is_empty() { "Untitled".to_string() } else { trimmed.to_string() }
}

#[cfg(test)]
mod tests {
    use super::export_stem;

    #[test]
    fn export_stems_are_filesystem_safe() {
        // (title, expected stem)
        let cases = [
            ("Report", "Report"),
            ("Q1/Q2: notes", "Q1-Q2- notes"),
            (r#"a\b:c*d?"e<f>g|h"#, "a-b-c-d-e-f-g-h"),
            ("line\nbreak", "line-break"),
            ("  Notes  ", "Notes"),
            ("---", "Untitled"),
            ("   ", "Untitled"),
            ("", "Untitled"),
        ];
        for (title, expected) in cases {
            assert_eq!(export_stem(title), expected, "stem: {title:?}");
        }
    }
}
