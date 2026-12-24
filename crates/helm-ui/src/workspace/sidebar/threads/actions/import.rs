use super::*;
use helm_core::{Entry, ProviderKind};
use std::io::{self, Read};

const MAX_BYTES: u64 = 16 * 1024 * 1024;

// Only accept the public export format. Never restore a provider session or queued work.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Conversation {
    title: String,
    provider: ProviderKind,
    entries: Vec<Entry>,
}

fn read_export(reader: impl Read) -> io::Result<Vec<Conversation>> {
    let mut bytes = Vec::new();
    reader.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("Export exceeds 16 MiB"));
    }
    let records: Vec<Conversation> = serde_json::from_slice(&bytes).map_err(|e| {
        io::Error::other(format!(
            "Expected a Helm JSON export at line {}, column {}",
            e.line(),
            e.column()
        ))
    })?;
    if records.is_empty() {
        return Err(io::Error::other("No conversations in this export"));
    }
    Ok(records)
}

fn append(model: &mut Model, project: usize, records: Vec<Conversation>) {
    for record in records {
        model.create_thread(project, &record.title);
        let thread = model.projects[project]
            .threads
            .last_mut()
            .expect("just created");
        thread.provider = record.provider;
        thread.entries = record.entries;
    }
}

impl Workspace {
    pub(in crate::workspace) fn import_conversations(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.nav.current().active_project else {
            return;
        };
        let space = self.nav.active;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import Helm JSON".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(mut paths))) => {
                    let Some(path) = paths.pop() else { return };
                    cx.background_executor()
                        .spawn(async move {
                            if !path.is_file() {
                                return Err(io::Error::other("Select a regular JSON file"));
                            }
                            read_export(std::fs::File::open(path)?)
                        })
                        .await
                }
                Ok(Ok(None)) => return,
                _ => Err(io::Error::other("Unable to open the file picker")),
            };
            let _ = this.update_in(cx, |this, w, cx| {
                let message = match result {
                    Err(error) => format!("Import failed: {error}"),
                    Ok(_)
                        if this.nav.active != space
                            || this.nav.current().active_project != Some(project) =>
                    {
                        "Import canceled because the active project changed".into()
                    }
                    Ok(records) => {
                        let count = records.len();
                        append(this.nav.current_mut(), project, records);
                        this.switch_location(space, Some(project), w, cx);
                        if count == 1 {
                            "Imported 1 conversation".into()
                        } else {
                            format!("Imported {count} conversations")
                        }
                    }
                };
                w.push_notification(message, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Model, ProviderKind, append, read_export};

    #[test]
    fn imports_multiple_threads_without_overwriting_or_resuming() {
        let mut model = Model::new("Test".into());
        let p = model.open_project("/test".into());
        model.create_thread(p, "Review");
        model.create_thread(p, "Second");
        let original = &mut model.projects[p].threads[1];
        original.provider = ProviderKind::OpenCode;
        original.entries.push(Entry::Summary("Plan".into()));
        original.session_id = Some("private".into());
        original.draft = "unsent".into();
        let data = super::export_data(&model.projects[p].threads, "json").unwrap();
        append(&mut model, p, read_export(data.as_bytes()).unwrap());
        let threads = &model.projects[p].threads;
        assert_eq!(threads.len(), 4);
        assert_ne!(threads[0].id, threads[2].id);
        assert_eq!(threads[1].draft, "unsent");
        let last = model.thread().unwrap();
        assert_eq!(last.title, "Second");
        assert_eq!(last.provider, ProviderKind::OpenCode);
        assert_eq!(last.entries, [Entry::Summary("Plan".into())]);
        assert!(last.session_id.is_none() && last.queue.is_empty() && last.draft.is_empty());
    }

    #[test]
    fn rejects_invalid_batches_before_creating_threads() {
        for data in [
            "[]",
            r#"[{"title":"Valid","provider":"Codex","entries":[]},{}]"#,
            r#"[{"title":"Bad","provider":"Codex","entries":[],"session_id":"other"}]"#,
        ] {
            assert!(read_export(data.as_bytes()).is_err());
        }
    }
}
