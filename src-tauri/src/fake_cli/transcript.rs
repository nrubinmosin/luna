use super::*;
use serde_json::json;

pub(super) struct Transcript {
    file: fs::File,
    provider: Provider,
    pub(super) id: String,
    cwd: PathBuf,
}

impl Transcript {
    pub(super) fn open(provider: Provider, account: &Path, cwd: &Path, id: &str, interactive: bool) -> Result<Self> {
        thread_id(id)?;
        let (file, first) = match provider {
            Provider::Claude => {
                let path = claude_transcript(account, cwd, id)?;
                (crate::secret::append_private(&private_path(&path)?)?, None)
            }
            Provider::Codex => {
                if let Some(path) = find_rollout(&account.join("sessions"), id)? {
                    (crate::secret::append_private(&private_path(&path)?)?, None)
                } else {
                    let now = crate::codex::session::local_at(crate::throttle::now_ms() as i64).ok_or("cannot read the local clock")?;
                    let year = format!("{:04}", now.year());
                    let month = format!("{:02}", now.month());
                    let day = format!("{:02}", now.day());
                    let dir = create_below(account, &["sessions", &year, &month, &day])?;
                    let path = dir.join(format!("rollout-{}-{id}.jsonl", now.strftime("%Y-%m-%dT%H-%M-%S")));
                    let source = if interactive { "cli" } else { "vscode" };
                    (crate::secret::create_private(&private_path(&path)?)?, Some(json!({"id": id, "cwd": cwd, "source": source})))
                }
            }
        };
        let mut this = Self { file, provider, id: id.into(), cwd: cwd.into() };
        if let Some(meta) = first {
            this.rollout("session_meta", meta)?;
        }
        Ok(this)
    }

    fn rollout(&mut self, kind: &str, payload: serde_json::Value) -> Result<()> {
        json_line(&mut self.file, &json!({"timestamp": jiff::Timestamp::now().to_string(), "type":kind, "payload":payload}))
    }

    pub(super) fn turn(&mut self, prompt: &str, answer: &str, user_id: Option<&str>) -> Result<()> {
        match self.provider {
            Provider::Claude => {
                let id = &self.id;
                let timestamp = jiff::Timestamp::now().to_string();
                let user = user_id.map(str::to_owned).unwrap_or_else(uuid);
                json_line(
                    &mut self.file,
                    &json!({
                        "type":"user", "uuid":user, "sessionId":id, "cwd":self.cwd, "timestamp":timestamp,
                        "promptSource":"typed", "turnOrigin":"human", "message":{"role":"user","content":prompt}
                    }),
                )?;
                json_line(
                    &mut self.file,
                    &json!({
                        "type":"assistant", "uuid":uuid(), "parentUuid":user, "sessionId":id, "cwd":self.cwd, "timestamp":timestamp,
                        "message":{"id":uuid(),"role":"assistant","model":MODEL,"content":[{"type":"text","text":answer}],"stop_reason":"end_turn"}
                    }),
                )
            }
            Provider::Codex => {
                let turn = uuid();
                self.codex_start(&turn, prompt)?;
                self.codex_complete(&turn, answer)
            }
        }
    }

    pub(super) fn codex_start(&mut self, turn: &str, prompt: &str) -> Result<()> {
        self.rollout("turn_context", json!({"model":MODEL,"cwd":self.cwd,"turn_id":turn}))?;
        self.rollout("event_msg", json!({"type":"task_started","turn_id":turn}))?;
        self.rollout("event_msg", json!({"type":"user_message","message":prompt}))?;
        self.rollout("response_item", json!({"type":"message","role":"user","content":[{"type":"input_text","text":prompt}]}))
    }

    pub(super) fn codex_complete(&mut self, turn: &str, answer: &str) -> Result<()> {
        self.rollout(
            "response_item",
            json!({"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":answer}]}),
        )?;
        self.rollout("event_msg", json!({"type":"task_complete","turn_id":turn,"last_agent_message":answer}))
    }

    pub(super) fn codex_abort(&mut self, turn: &str, reason: &str) -> Result<()> {
        self.rollout("event_msg", json!({"type":"turn_aborted","turn_id":turn,"reason":reason}))
    }
}

fn claude_transcript(account: &Path, cwd: &Path, id: &str) -> Result<PathBuf> {
    let project = crate::claude::session::encode_project_dir(cwd.to_str().ok_or("working directory is not UTF-8")?);
    let projects = create_below(account, &["projects"])?;
    let current = projects.join(&project);
    let name = format!("{id}.jsonl");
    let existing = |dir: &Path| -> Result<Option<PathBuf>> {
        let path = dir.join(&name);
        match plain_file(&path) {
            Err(e) if not_found(e.as_ref()) => Ok(None),
            checked => checked.map(|()| Some(path)),
        }
    };
    match real_dir(&current) {
        Ok(()) => {
            if let Some(path) = existing(&current)? {
                return Ok(path);
            }
        }
        Err(e) if not_found(e.as_ref()) => {}
        Err(e) => return Err(e),
    }
    // A resumed Claude session may belong to another project, but that
    // search must not stat files across a link out of the fake account.
    for entry in fs::read_dir(projects)? {
        let dir = entry?.path();
        if dir != current {
            real_dir(&dir)?;
            if let Some(path) = existing(&dir)? {
                return Ok(path);
            }
        }
    }
    Ok(create_below(account, &["projects", &project])?.join(name))
}

fn find_rollout(sessions: &Path, id: &str) -> Result<Option<PathBuf>> {
    match real_dir(sessions) {
        Err(e) if not_found(e.as_ref()) => return Ok(None),
        checked => checked?,
    }
    // The production reader can inspect paths in its selected account.
    // The fake additionally refuses links before listing any directory.
    fn scan(dir: &Path, depths: &[usize], id: &str) -> Result<Option<PathBuf>> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if let Some((digits, rest)) = depths.split_first() {
                if name.len() != *digits || !name.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                real_dir(&entry.path())?;
                if let Some(found) = scan(&entry.path(), rest, id)? {
                    return Ok(Some(found));
                }
            } else if crate::codex::session::parse_name(name).is_some_and(|(_, thread)| thread == id) {
                let path = entry.path();
                plain_file(&path)?;
                return Ok(Some(path));
            }
        }
        Ok(None)
    }
    scan(sessions, &[4, 2, 2], id)
}

/// The private ACL writer calls the Win32 file API directly. A Claude project
/// name encodes the whole cwd, so the file can exceed MAX_PATH in a worktree.
fn private_path(path: &Path) -> Result<PathBuf> {
    if cfg!(windows) {
        let parent = path.parent().ok_or("no parent for fake CLI file")?.canonicalize()?;
        Ok(parent.join(path.file_name().ok_or("no name for fake CLI file")?))
    } else {
        Ok(path.to_owned())
    }
}

pub(super) struct Registry {
    path: PathBuf,
    record: serde_json::Value,
}

impl Registry {
    pub(super) fn open(account: &Path, cwd: &Path, id: &str, pid: u32) -> Result<Self> {
        let path = create_below(account, &["sessions"])?.join(format!("{pid}.json"));
        let mut file = crate::secret::create_private(&path)?;
        let registry = Self {
            path,
            record: json!({
                "pid":pid,"sessionId":id,"cwd":cwd,"status":"idle","entrypoint":"cli","startedAt":crate::throttle::now_ms()
            }),
        };
        json_line(&mut file, &registry.record)?;
        Ok(registry)
    }

    pub(super) fn status(&mut self, status: &str) -> Result<()> {
        self.record["status"] = json!(status);
        self.record["statusUpdatedAt"] = json!(crate::throttle::now_ms());
        crate::secret::write_private(&self.path, &serde_json::to_vec(&self.record)?)?;
        Ok(())
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
