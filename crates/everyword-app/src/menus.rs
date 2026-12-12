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
}

impl EditorShell {
    pub(super) fn export(&self, export: Export, window: &mut Window, cx: &mut Context<Self>) {
        let title = self
            .document
            .title
            .replace(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c), "-");
        let title = if title.trim_matches('-').is_empty() { "Untitled".to_string() } else { title };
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
