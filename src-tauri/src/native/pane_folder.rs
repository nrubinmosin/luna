//! Resolves a pane folder from the host's saved chat list.

use crate::{boundary, checkout, paths};
use luna_window::state::WindowState;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChatId {
    id: String,
}

struct Launch {
    path: PathBuf,
    project: Option<(PathBuf, bool)>,
    derived: bool,
}

impl Launch {
    fn description(&self) -> Value {
        let (label, worktree) = self.project.as_ref().map_or((self.path.as_path(), false), |(repo, linked)| (repo.as_path(), *linked));
        let name = label.file_name().unwrap_or(label.as_os_str());
        json!({ "path": self.path, "name": name.to_string_lossy(), "worktree": worktree })
    }
}

fn resolve(state: &WindowState, id: &str) -> Result<Launch, String> {
    let chat = state.find(id).ok_or("The saved chat was not found")?;
    let folder = state.folder_of(id).ok_or("The chat has no saved launch folder")?;
    let saved = boundary::absolute(&folder.path)?;
    if let Some((path, project)) = chat.worktree_path.as_deref().and_then(|path| checkout::verified_pane_worktree(&saved, Path::new(path)))
    {
        return Ok(Launch { path, project: Some((project, true)), derived: true });
    }
    let project = checkout::pane_repository(&saved);
    Ok(Launch { path: saved, project, derived: false })
}

fn target(args: Value) -> Result<Launch, String> {
    let ChatId { id } = serde_json::from_value(args).map_err(|why| format!("bad arguments: {why}"))?;
    if id.is_empty() || id.len() > 1024 {
        return Err("Invalid chat ID".into());
    }
    super::state_writer().flush(super::QUIT_FLUSH)?;
    resolve(&super::state_file::saved_launches(&paths::data_dir())?, &id)
}

pub(super) fn repository(args: Value) -> Result<Value, String> {
    Ok(target(args)?.description())
}

fn available(launch: &Launch) -> bool {
    if launch.derived {
        checkout::plain_pane_directory(&launch.path)
    } else {
        launch.path.is_dir()
    }
}

pub(super) fn open(args: Value) -> Result<Value, String> {
    let launch = target(args)?;
    let error = if available(&launch) {
        crate::desktop::open_directory(&launch.path).err()
    } else {
        Some("The launch folder is unavailable".to_owned())
    };
    Ok(json!({ "folder": launch.description(), "error": error }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved_chat(project: &Path, worktree: &Path) -> WindowState {
        WindowState::read(&json!({
            "version": 1,
            "folders": [{
                "id": "folder", "path": project, "open": true,
                "chats": [{ "id": "chat", "name": "Chat", "provider": "claude", "account": "work", "worktreePath": worktree }]
            }],
            "boards": []
        }))
        .unwrap()
        .0
    }

    #[test]
    fn pane_folder_commands_only_accept_a_chat_id() {
        let args = json!({ "id": "chat", "path": "unrelated" });
        assert!(serde_json::from_value::<ChatId>(args).is_err());
        assert!(resolve(&WindowState::default(), "unknown").is_err());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn pane_folder_commands_stay_with_the_saved_project_and_refuse_links() {
        let base = std::env::temp_dir().join(format!("luna-pane-folders-{}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let project = base.join("project");
        let other = base.join("other");
        let linked = |repo: &Path, name: &str| {
            let worktree = base.join(name);
            let admin = repo.join(".git").join("worktrees").join(name);
            std::fs::create_dir_all(&admin).unwrap();
            std::fs::create_dir_all(worktree.join("sub")).unwrap();
            std::fs::write(worktree.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
            std::fs::write(admin.join("commondir"), "../..\n").unwrap();
            std::fs::write(admin.join("gitdir"), format!("{}\n", worktree.join(".git").display())).unwrap();
            worktree
        };
        let own = linked(&project, "own");
        let foreign = linked(&other, "foreign");
        let link = base.join("link");
        checkout::link_dir(&link, &own);
        let file = base.join("file");
        std::fs::write(&file, "").unwrap();
        let missing = base.join("missing");
        let own_sub = own.join("sub");
        let accepted = resolve(&saved_chat(&project, &own_sub), "chat").unwrap();
        assert!(accepted.derived && available(&accepted));
        assert_eq!(accepted.path, own_sub);
        for path in [&other, &foreign, &link.join("sub"), &file, &missing] {
            let launch = resolve(&saved_chat(&project, path), "chat").unwrap();
            assert!(!launch.derived);
            assert_eq!(launch.path, project);
        }
        for path in [&file, &missing] {
            assert!(!available(&resolve(&saved_chat(path, &own), "chat").unwrap()));
        }
        let via_link = Launch { path: link.join("sub"), derived: true, project: None };
        assert!(!available(&via_link));
        assert!(available(&resolve(&saved_chat(&link, &missing), "chat").unwrap()));
        #[cfg(windows)]
        {
            let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".into());
            for name in [host.as_str(), "unrelated.invalid"] {
                let share = format!(r"\\{name}\share\folder");
                let share = Path::new(&share);
                let launch = resolve(&saved_chat(&project, share), "chat").unwrap();
                assert_eq!(launch.path, project);
                assert!(!checkout::plain_pane_directory(share));
            }
        }
        #[cfg(windows)]
        let outside = r"\\localhost\share\project\.git\worktrees\own";
        #[cfg(target_os = "linux")]
        let outside = "/proc/.git/worktrees/own";
        #[cfg(all(unix, not(target_os = "linux")))]
        let outside = "/net/project/.git/worktrees/own";
        std::fs::write(own.join(".git"), format!("gitdir: {outside}\n")).unwrap();
        assert_eq!(checkout::pane_repository(&own_sub), Some((own, false)));
        assert_eq!(resolve(&saved_chat(&project, &own_sub), "chat").unwrap().path, project);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
